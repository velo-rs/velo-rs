// What TinyUSB is built with: one drive, nothing else.
#pragma once
#include "esp_attr.h"

#define CFG_TUSB_OS OPT_OS_FREERTOS
#define CFG_TUSB_OS_INC_PATH freertos/
#define CFG_TUSB_DEBUG 0
#define CFG_TUD_ENABLED 1
#define CFG_TUSB_RHPORT0_MODE (OPT_MODE_DEVICE | OPT_MODE_FULL_SPEED)
#define CFG_TUD_MAX_SPEED OPT_MODE_FULL_SPEED
#define CFG_TUD_ENDPOINT0_SIZE 64

#define CFG_TUD_MSC 1
// This buffer is there all the time, and the fast memory is needed when there is no cable. So it lies in the memory of the
// real time clock, 8 KB that hardly anything else uses. The external memory would need an option of the system that also
// changes the buffers of Wi-Fi.
#define CFG_TUD_MSC_EP_BUFSIZE (4 * 1024)
#define CFG_TUD_MEM_SECTION RTC_NOINIT_ATTR
#define CFG_TUD_MEM_ALIGN __attribute__((aligned(64)))
