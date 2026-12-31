// MIT. Credentials in flash, for a start without USB. The passphrase is stored
// unencrypted, like the node key. NVS only marks a value as erased unless it is
// told to purge: it would stay readable until its page is reused.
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
void air_erase(void) {
    nvs_handle_t nvs;
    if (nvs_open("air", NVS_READWRITE_PURGE, &nvs) == ESP_OK) {
        nvs_erase_all(nvs);
        nvs_purge_all(nvs); // values that an earlier version replaced
        nvs_commit(nvs);
        nvs_close(nvs);
    }
}
