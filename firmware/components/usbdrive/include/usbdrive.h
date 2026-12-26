// The storage chip as a USB drive. The Rust side is `src/drive.rs`.
#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "sd_protocol_types.h"

typedef struct {
    uint32_t read;    // blocks of 512 bytes since the start
    uint32_t written;
    uint32_t errors;
    uint32_t quiet_ms; // since the last block
    uint8_t mounted;   // a computer has set it up
    uint8_t asleep;    // the computer is silent: asleep, or the cable is out
    uint8_t ejected;   // the computer has let go of the drive
} usbdrive_state_t;

// Takes the port away from the serial console and shows the chip on it. The card must not be used by anything else.
esp_err_t usbdrive_start(sdmmc_card_t *card, bool writable);
void usbdrive_state(usbdrive_state_t *to);
// Goes away from the computer, and gives the port back.
void usbdrive_stop(void);
// Gives the port back to the serial console if it does not have it. The switch survives a restart. Says whether it had to.
bool usbdrive_port_back(void);
