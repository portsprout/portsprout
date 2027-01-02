// MIT. The hardened profile. See docs/architecture/hardened-profile.md.
#include "hardened.h"
#include <string.h>
#include "driver/gpio.h"
#include "esp_efuse.h"
#include "esp_efuse_table.h"
#include "esp_flash_encrypt.h"
#include "esp_partition.h"
#include "esp_secure_boot.h"
#include "esp_system.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "nvs_flash.h"
#include "storage.h"

enum { SETTINGS_DAMAGED = 251, DOWNLOAD_MODE_OPEN = 252, NOT_PROTECTED = 253 };
static int blocked = NOT_PROTECTED;
int air_blocked(void) { return blocked; }

static const esp_partition_t *find(esp_partition_subtype_t type) {
    return esp_partition_find_first(ESP_PARTITION_TYPE_DATA, type, NULL);
}
static bool erased(const esp_partition_t *partition) {
    uint32_t words[32];
    for (size_t at = 0; at < partition->size; at += sizeof words) {
        if (esp_partition_read_raw(partition, at, words, sizeof words) != ESP_OK) return false;
        for (int i = 0; i < 32; i++)
            if (words[i] != UINT32_MAX) return false;
    }
    return true;
}

// The network is stored last. If it is missing, the setup was not completed or something is
// damaged. Whoever sets up the board now must not get the identity and the keys it had.
static bool incomplete(void) {
    uint8_t wifi[256];
    uint32_t peer;
    size_t n = air_saved(wifi, sizeof wifi, &peer);
    memset(wifi, 0, sizeof wifi);
    __asm__ volatile("" : : "r"(wifi) : "memory"); // keeps the compiler from leaving it out
    nvs_iterator_t found = NULL;
    bool stored = nvs_entry_find(NVS_DEFAULT_PART_NAME, NULL, NVS_TYPE_ANY, &found) == ESP_OK;
    nvs_release_iterator(found);
    return !n && stored;
}

static esp_err_t open_settings(void) {
    const esp_partition_t *keys = find(ESP_PARTITION_SUBTYPE_DATA_NVS_KEYS);
    const esp_partition_t *settings = find(ESP_PARTITION_SUBTYPE_DATA_NVS);
    if (!keys || !settings) return ESP_ERR_NOT_FOUND;
    nvs_sec_cfg_t cfg;
    esp_err_t err = nvs_flash_read_security_cfg(keys, &cfg);
    // The first start, one that lost power while it wrote the key, or a reset that did.
    if (err == ESP_ERR_NVS_KEYS_NOT_INITIALIZED || (err == ESP_ERR_NVS_CORRUPT_KEY_PART && erased(settings))) {
        err = esp_partition_erase_range(settings, 0, settings->size);
        if (err == ESP_OK) err = nvs_flash_generate_keys(keys, &cfg);
    }
    if (err == ESP_OK) err = nvs_flash_secure_init(&cfg);
    if (err == ESP_OK && incomplete()) {
        nvs_flash_deinit();
        err = esp_partition_erase_range(settings, 0, settings->size);
        if (err == ESP_OK) err = nvs_flash_secure_init(&cfg);
    }
    memset(&cfg, 0, sizeof cfg);
    __asm__ volatile("" : : "r"(&cfg) : "memory");
    return err;
}

void air_hardened_start(void) {
    bool encrypted = esp_flash_encryption_cfg_verify_release_mode();
    if (!esp_efuse_read_field_bit(ESP_EFUSE_DIS_DOWNLOAD_MODE)) {
        // The computer compares the eFuses, and then turns the download mode off.
        if (encrypted && esp_secure_boot_enabled()) blocked = DOWNLOAD_MODE_OPEN;
        return;
    }
    if (!encrypted || !esp_secure_boot_cfg_verify_release_mode()) return;
    // Settings that cannot be opened stay. Only the reset erases them.
    blocked = open_settings() == ESP_OK ? 0 : SETTINGS_DAMAGED;
}

bool air_button(void) {
    gpio_config_t input = {.pin_bit_mask = 1ULL << GPIO_NUM_9, .mode = GPIO_MODE_INPUT, .pull_up_en = true};
    return gpio_config(&input) == ESP_OK && !gpio_get_level(GPIO_NUM_9);
}

// The key goes first. If the power fails after that, the next start finds none and completes
// the reset.
void air_hardened_reset(void) {
    const esp_partition_t *keys = find(ESP_PARTITION_SUBTYPE_DATA_NVS_KEYS);
    const esp_partition_t *settings = find(ESP_PARTITION_SUBTYPE_DATA_NVS);
    if (!keys || !settings || esp_partition_erase_range(keys, 0, keys->size) != ESP_OK) return;
    nvs_flash_deinit();
    esp_partition_erase_range(settings, 0, settings->size);
    // A chip that starts with the button pressed chooses the download mode, which is off.
    for (int i = 0; i < 50 && air_button(); i++) vTaskDelay(pdMS_TO_TICKS(100));
    esp_restart();
}
