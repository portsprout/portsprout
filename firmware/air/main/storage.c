// MIT. Settings in flash, for a start without USB. Outside the hardened profile the
// passphrase is stored unencrypted, like the keys of the services. NVS only marks a value as erased unless it is
// told to purge: it would stay readable until its page is reused. A loss of power leaves
// each value old or new, but nvs_commit() does not join several values.
#include "storage.h"
#include "nvs.h"

size_t air_saved(uint8_t *buf, size_t len, uint32_t *peer) {
    nvs_handle_t nvs;
    if (nvs_open("air", NVS_READONLY, &nvs) != ESP_OK) return 0;
    if (nvs_get_blob(nvs, "wifi", buf, &len) != ESP_OK || nvs_get_u32(nvs, "peer", peer) != ESP_OK) len = 0;
    nvs_close(nvs);
    return len;
}
bool air_save(const uint8_t *buf, size_t len, uint32_t peer) {
    nvs_handle_t nvs;
    if (nvs_open("air", NVS_READWRITE_PURGE, &nvs) != ESP_OK) return false;
    bool ok = nvs_set_blob(nvs, "wifi", buf, len) == ESP_OK && nvs_set_u32(nvs, "peer", peer) == ESP_OK &&
              nvs_commit(nvs) == ESP_OK;
    nvs_close(nvs);
    return ok;
}
bool air_save_peer(uint32_t peer) {
    nvs_handle_t nvs;
    if (nvs_open("air", NVS_READWRITE_PURGE, &nvs) != ESP_OK) return false;
    bool ok = nvs_set_u32(nvs, "peer", peer) == ESP_OK && nvs_commit(nvs) == ESP_OK;
    nvs_close(nvs);
    return ok;
}

// Returns 0 if there is no such value, and SIZE_MAX if it cannot be read.
size_t air_get(const char *area, const char *name, void *buf, size_t len) {
    nvs_handle_t nvs;
    esp_err_t err = nvs_open(area, NVS_READONLY, &nvs);
    if (err == ESP_OK) {
        err = nvs_get_blob(nvs, name, buf, &len);
        nvs_close(nvs);
    }
    return err == ESP_OK ? len : err == ESP_ERR_NVS_NOT_FOUND ? 0 : SIZE_MAX;
}
bool air_put(const char *area, const char *name, const void *buf, size_t len) {
    nvs_handle_t nvs;
    if (nvs_open(area, NVS_READWRITE_PURGE, &nvs) != ESP_OK) return false;
    esp_err_t err = nvs_set_blob(nvs, name, buf, len);
    // The old value was damaged. The new one is stored, and the second call compares only.
    if (err == ESP_ERR_NVS_NOT_FOUND) err = nvs_set_blob(nvs, name, buf, len);
    bool ok = err == ESP_OK && nvs_commit(nvs) == ESP_OK;
    nvs_close(nvs);
    return ok;
}
bool air_erase(const char *area) {
    nvs_handle_t nvs;
    esp_err_t err = nvs_open(area, NVS_READONLY, &nvs);
    if (err == ESP_ERR_NVS_NOT_FOUND) return true;
    if (err == ESP_OK) nvs_close(nvs);
    if (nvs_open(area, NVS_READWRITE_PURGE, &nvs) != ESP_OK) return false;
    bool ok = nvs_erase_all(nvs) == ESP_OK;
    ok = nvs_purge_all(nvs) == ESP_OK && ok; // values that an earlier version replaced
    ok = nvs_commit(nvs) == ESP_OK && ok;
    nvs_close(nvs);
    return ok;
}
