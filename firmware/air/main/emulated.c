// MIT. For tests in QEMU, which has no radio and no USB port. The linker replaces
// the functions of bridge.c with these, so that the code under test is unchanged.
//
// The build adds "_qemu" or "_hard" to the name of the image. A board refuses such an update,
// and airctl reports the name.
#include <string.h>
#include "esp_eth.h"
#include "esp_event.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_rom_serial_output.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "hal/uart_ll.h"
#include "lwip/dns.h"
#include "soc/gpio_reg.h"

static bool got_ip;
static uint32_t network_changes;

// Without the UART driver, whose receive interrupts are not reliable in QEMU.
int __wrap_air_usb_read(uint8_t *buf, size_t len, uint32_t ms) {
    uart_dev_t *uart = UART_LL_GET_HW(0);
    for (int64_t end = esp_timer_get_time() + ms * 1000; !uart_ll_get_rxfifo_len(uart); vTaskDelay(1))
        if (esp_timer_get_time() > end) return 0;
    uint32_t n = uart_ll_get_rxfifo_len(uart);
    if (n > len) n = len;
    uart_ll_read_rxfifo(uart, buf, n);
    return n;
}
bool __wrap_air_usb_write(const uint8_t *buf, size_t len, uint32_t ms) {
    flockfile(stdout); // against log lines in the middle of a frame
    while (len--) esp_rom_output_tx_one_char(*buf++);
    funlockfile(stdout);
    return true;
}

static void on_ip(void *arg, esp_event_base_t base, int32_t id, void *data) {
    // The test answers on the port that lwip is built with, on the gateway.
    ip_addr_t server = IPADDR4_INIT(((ip_event_got_ip_t *)data)->ip_info.gw.addr);
    dns_setserver(0, &server);
    got_ip = true;
    network_changes++;
}
// The smallest free stack of each task, for the choice of its size.
static void report(void *arg) {
    static TaskStatus_t tasks[24];
    UBaseType_t n = uxTaskGetSystemState(tasks, 24, NULL);
    for (UBaseType_t i = 0; i < n; i++)
        ESP_LOGW("emulated", "stack %s %u", tasks[i].pcTaskName, (unsigned)tasks[i].usStackHighWaterMark);
    ESP_LOGW("emulated", "heap free %u minimum %u", (unsigned)heap_caps_get_free_size(MALLOC_CAP_8BIT),
             (unsigned)heap_caps_get_minimum_free_size(MALLOC_CAP_8BIT));
}

// The credentials are not used.
bool __wrap_air_wifi_start(const uint8_t *ssid, size_t ssid_len, const uint8_t *pass, size_t pass_len) {
    ESP_LOGW("emulated", "TEST IMAGE: Ethernet of QEMU instead of Wi-Fi");
    eth_mac_config_t mac = ETH_MAC_DEFAULT_CONFIG();
    eth_phy_config_t phy = ETH_PHY_DEFAULT_CONFIG();
    phy.autonego_timeout_ms = 100;
    esp_eth_config_t config = ETH_DEFAULT_CONFIG(esp_eth_mac_new_openeth(&mac), esp_eth_phy_new_generic(&phy));
    esp_eth_handle_t eth;
    ESP_ERROR_CHECK(esp_eth_driver_install(&config, &eth));
    esp_netif_config_t netif = ESP_NETIF_DEFAULT_ETH();
    ESP_ERROR_CHECK(esp_netif_attach(esp_netif_new(&netif), esp_eth_new_netif_glue(eth)));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_ETH_GOT_IP, on_ip, NULL));
    ESP_ERROR_CHECK(esp_eth_start(eth));
    esp_timer_handle_t timer;
    esp_timer_create_args_t every = {.callback = report, .name = "report"};
    ESP_ERROR_CHECK(esp_timer_create(&every, &timer));
    return esp_timer_start_periodic(timer, 10 * 1000000) == ESP_OK;
}
// There is no button. An unused strapping pin, GPIO8, takes its place: high means pressed.
bool __wrap_air_button(void) { return REG_READ(GPIO_STRAP_REG) & BIT(2); }
bool __wrap_air_wifi_up(void) { return got_ip; }
int __wrap_air_rssi(void) { return 0; }
uint32_t __wrap_air_network_changes(void) { return network_changes; }
esp_netif_t *__wrap_air_network(char name[32], size_t *len) {
    if (!got_ip) return NULL;
    *len = strlen(strcpy(name, "emulated"));
    return esp_netif_get_handle_from_ifkey("ETH_DEF");
}
