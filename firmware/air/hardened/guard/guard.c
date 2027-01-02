// MIT. The bootloader of ESP-IDF turns on missing protections by itself, which cannot be
// undone. With this file it stops instead: only the computer that sets up a board writes them.
#include "esp_flash_encrypt.h"
#include "esp_rom_sys.h"
#include "esp_secure_boot.h"

void bootloader_hooks_include(void) {} // the linker looks for it, and so finds this file

void bootloader_after_init(void) {
    if (esp_secure_boot_enabled() && esp_get_flash_encryption_mode() == ESP_FLASH_ENC_MODE_RELEASE) return;
    esp_rom_printf("this chip is not protected, and stays as it is\n");
    for (;;) {} // until the watchdog restarts the chip. Meanwhile a computer can write another program.
}
