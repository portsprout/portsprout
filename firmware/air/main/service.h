// MIT. What bridge.c provides to the one VPN service in the image. The service
// provides air_tunnel_name() of listen.h.
#pragma once
#include <stddef.h>
#include "esp_netif.h"

int air_tx_power_dbm(void);
esp_netif_t *air_network(char name[32], size_t *len);
