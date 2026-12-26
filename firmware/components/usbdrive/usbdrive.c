// The storage chip as a USB drive, with TinyUSB. Blocks go from the chip to the computer as they are; what is a file is
// the computer's business. Unless changes are allowed nothing is ever written.
#include "usbdrive.h"
#include <string.h>
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_private/usb_phy.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "hal/usb_serial_jtag_ll.h"
#include "sdmmc_cmd.h"
#include "soc/rtc_cntl_struct.h"
#include "tusb.h"

static sdmmc_card_t *chip;
static bool changes;
static usb_phy_handle_t phy;
static volatile uint32_t blocks_read, blocks_written, errors, used_at;
static volatile bool asleep, ejected;
// What the chip reads and writes goes through this: it can only reach some of the memory. When files are read from end to
// end, the next blocks are already here.
#define AHEAD 64
static uint8_t *held;
static uint32_t held_from, held_count;

// ---- What it is ----

static const tusb_desc_device_t device = {
    .bLength = sizeof(tusb_desc_device_t),
    .bDescriptorType = TUSB_DESC_DEVICE,
    .bcdUSB = 0x0200,
    .bMaxPacketSize0 = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor = 0x303A,  // Espressif, with the number their own software uses for a drive
    .idProduct = 0x4002,
    .bcdDevice = 0x0100,
    .iManufacturer = 1,
    .iProduct = 2,
    .iSerialNumber = 3,
    .bNumConfigurations = 1,
};
static const uint8_t configuration[] = {
    TUD_CONFIG_DESCRIPTOR(1, 1, 0, TUD_CONFIG_DESC_LEN + TUD_MSC_DESC_LEN, 0, 500),
    TUD_MSC_DESCRIPTOR(0, 0, 0x01, 0x81, 64),
};
uint8_t const *tud_descriptor_device_cb(void) { return (uint8_t const *)&device; }
uint8_t const *tud_descriptor_configuration_cb(uint8_t index) { return configuration; }
uint16_t const *tud_descriptor_string_cb(uint8_t index, uint16_t language) {
    static const uint16_t *const words[] = {u"v\u00e9lo-rs", u"v\u00e9lo-rs", u"000001"};
    static uint16_t out[16];
    size_t n = 0;
    if (index == 0) {
        out[++n] = 0x0409;
    } else if (index <= TU_ARRAY_SIZE(words)) {
        for (const uint16_t *w = words[index - 1]; *w && n < 15; w++) out[++n] = *w;
    } else {
        return NULL;
    }
    out[0] = (uint16_t)((TUSB_DESC_STRING << 8) | (2 * n + 2));
    return out;
}

// ---- What the computer asks ----

uint32_t tud_msc_inquiry2_cb(uint8_t lun, scsi_inquiry_resp_t *r, uint32_t size) {
    memcpy(r->vendor_id, "velo-rs ", 8);
    memcpy(r->product_id, "Storage         ", 16);
    memcpy(r->product_rev, "1.0 ", 4);
    return sizeof(scsi_inquiry_resp_t);
}
bool tud_msc_test_unit_ready_cb(uint8_t lun) {
    if (!ejected) return true;
    tud_msc_set_sense(lun, SCSI_SENSE_NOT_READY, 0x3a, 0x00);  // no medium
    return false;
}
void tud_msc_capacity_cb(uint8_t lun, uint32_t *count, uint16_t *size) {
    *count = chip->csd.capacity;
    *size = chip->csd.sector_size;
}
bool tud_msc_start_stop_cb(uint8_t lun, uint8_t power, bool start, bool load_eject) {
    if (load_eject && !start) ejected = true;
    return true;
}
bool tud_msc_is_writable_cb(uint8_t lun) { return changes; }

static bool inside(uint32_t block, uint32_t offset, uint32_t size) {
    uint32_t n = size / 512;
    return offset == 0 && size % 512 == 0 && !ejected && block < chip->csd.capacity && n <= chip->csd.capacity - block;
}
int32_t tud_msc_read10_cb(uint8_t lun, uint32_t block, uint32_t offset, void *to, uint32_t size) {
    used_at = esp_log_timestamp();
    uint32_t n = size / 512;
    if (!inside(block, offset, size) || n > AHEAD) {
        errors++;
        return TUD_MSC_RET_ERROR;
    }
    if (block < held_from || block + n > held_from + held_count) {
        uint32_t left = chip->csd.capacity - block;
        uint32_t get = held_count && block == held_from + held_count ? AHEAD : n;
        if (get > left) get = left;
        held_count = 0;
        if (sdmmc_read_sectors(chip, held, block, get) != ESP_OK) {
            errors++;
            return TUD_MSC_RET_ERROR;
        }
        held_from = block;
        held_count = get;
    }
    memcpy(to, held + (block - held_from) * 512, size);
    blocks_read += n;
    return size;
}
int32_t tud_msc_write10_cb(uint8_t lun, uint32_t block, uint32_t offset, uint8_t *from, uint32_t size) {
    used_at = esp_log_timestamp();
    bool may = changes && inside(block, offset, size) && size / 512 <= AHEAD;
    held_count = 0;
    if (may) memcpy(held, from, size);
    if (!may || sdmmc_write_sectors(chip, held, block, size / 512) != ESP_OK) {
        errors++;
        return TUD_MSC_RET_ERROR;
    }
    blocks_written += size / 512;
    return size;
}
int32_t tud_msc_scsi_cb(uint8_t lun, uint8_t const command[16], void *buffer, uint16_t size) {
    // "Write out what you still hold": nothing is held back here.
    if (command[0] == 0x35) return 0;
    tud_msc_set_sense(lun, SCSI_SENSE_ILLEGAL_REQUEST, 0x20, 0x00);
    return -1;
}
void tud_suspend_cb(bool remote_wakeup) { asleep = true; }
void tud_resume_cb(void) { asleep = false; }
void tud_mount_cb(void) { asleep = false; }
void tud_umount_cb(void) { asleep = true; }

// ---- The port ----

static void run(void *who_waits) {
    // Here and not in `usbdrive_start`: the interrupt belongs to the processor that asks for it.
    const tusb_rhport_init_t how = {.role = TUSB_ROLE_DEVICE, .speed = TUSB_SPEED_FULL};
    bool ok = tusb_init(0, &how);
    xTaskNotify((TaskHandle_t)who_waits, ok ? 1 : 2, eSetValueWithOverwrite);
    while (ok) tud_task();
    vTaskDelete(NULL);
}

esp_err_t usbdrive_start(sdmmc_card_t *card, bool writable) {
    chip = card;
    changes = writable;
    if (card->csd.sector_size != 512) return ESP_ERR_NOT_SUPPORTED;
    held = heap_caps_aligned_alloc(64, AHEAD * 512, MALLOC_CAP_DMA | MALLOC_CAP_INTERNAL);
    if (!held) return ESP_ERR_NO_MEM;
    const usb_phy_config_t to = {
        .controller = USB_PHY_CTRL_OTG,
        .target = USB_PHY_TARGET_INT,
        .otg_mode = USB_OTG_MODE_DEVICE,
        .otg_speed = USB_PHY_SPEED_FULL,
    };
    esp_err_t e = usb_new_phy(&to, &phy);
    if (e != ESP_OK) return e;
    uint32_t said = 0;
    if (xTaskCreatePinnedToCore(run, "usb", 5120, xTaskGetCurrentTaskHandle(), 8, NULL, 0) != pdPASS) return ESP_ERR_NO_MEM;
    xTaskNotifyWait(0, UINT32_MAX, &said, pdMS_TO_TICKS(2000));
    return said == 1 ? ESP_OK : ESP_FAIL;
}
void usbdrive_state(usbdrive_state_t *to) {
    *to = (usbdrive_state_t){
        .read = blocks_read,
        .written = blocks_written,
        .errors = errors,
        .quiet_ms = esp_log_timestamp() - used_at,
        .mounted = tud_inited() && tud_mounted(),
        .asleep = asleep,
        .ejected = ejected,
    };
}
void usbdrive_stop(void) {
    if (tud_inited()) tud_disconnect();
    // Long enough for the computer to notice.
    vTaskDelay(pdMS_TO_TICKS(400));
    if (phy) usb_del_phy(phy);
    phy = NULL;
    usbdrive_port_back();
}
bool usbdrive_port_back(void) {
    bool away = RTCCNTL.usb_conf.sw_hw_usb_phy_sel && RTCCNTL.usb_conf.sw_usb_phy_sel;
    if (away) {
        usb_serial_jtag_ll_phy_enable_external(false);
        usb_serial_jtag_ll_phy_disable_pull_override();
        usb_serial_jtag_ll_phy_enable_pad(true);
    }
    return away;
}
