// MIT. What a chip with all protections does at its first starts. For the emulator only:
// on a chip this program would write eFuses, which cannot be undone.
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "esp_efuse.h"
#include "esp_efuse_table.h"
#include "esp_flash_encrypt.h"
#include "esp_ota_ops.h"
#include "esp_secure_boot.h"
#include "esp_system.h"
#include "nvs.h"
#include "nvs_flash.h"

static const char SECRET[] = "a value that only the board may know";

void hardened(bool is_update) {
    esp_efuse_block_t key;
    assert(esp_secure_boot_enabled());
    assert(esp_get_flash_encryption_mode() == ESP_FLASH_ENC_MODE_RELEASE);
    assert(esp_efuse_find_purpose(ESP_EFUSE_KEY_PURPOSE_XTS_AES_128_KEY, &key) && esp_efuse_get_key_dis_read(key));
    assert(esp_efuse_read_field_bit(ESP_EFUSE_ENABLE_SECURITY_DOWNLOAD));
    assert(esp_efuse_read_field_bit(ESP_EFUSE_DIS_PAD_JTAG) && esp_efuse_read_field_bit(ESP_EFUSE_DIS_USB_JTAG));
    // The two keys that have signed the bootloader. Nobody can add a third one.
    assert(!esp_efuse_get_digest_revoke(0) && !esp_efuse_get_digest_revoke(1) && esp_efuse_get_digest_revoke(2));
    printf("protected, eFuse version %lu\n", esp_efuse_read_secure_version());

    nvs_handle_t nvs;
    char found[sizeof SECRET] = "";
    size_t len = sizeof found;
    uint8_t failed = 0;
    ESP_ERROR_CHECK(nvs_flash_init()); // creates the key of the settings at the first start
    ESP_ERROR_CHECK(nvs_open("test", NVS_READWRITE, &nvs));
    if (nvs_get_blob(nvs, "secret", found, &len) == ESP_ERR_NVS_NOT_FOUND) {
        ESP_ERROR_CHECK(nvs_set_blob(nvs, "secret", SECRET, sizeof SECRET));
        printf("secret stored\n");
    } else {
        printf("secret %s\n", memcmp(found, SECRET, sizeof SECRET) ? "lost" : "kept");
    }
    nvs_get_u8(nvs, "failed", &failed);
    if (is_update && !failed) ESP_ERROR_CHECK(nvs_set_u8(nvs, "failed", 1));
    ESP_ERROR_CHECK(nvs_commit(nvs));
    nvs_close(nvs);
    if (!is_update) return;
    if (!failed) {
        printf("not confirmed\n"); // as if no manager had reached it
        esp_restart();
    }
    ESP_ERROR_CHECK(esp_ota_mark_app_valid_cancel_rollback());
    printf("confirmed, eFuse version %lu\n", esp_efuse_read_secure_version());
}
