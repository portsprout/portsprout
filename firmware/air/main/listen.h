// MIT. Sockets of the test service.
#pragma once
#include <stdbool.h>
#include <stdint.h>

// The tunnel address that may update the board. 0 for none.
void air_reserve(uint32_t peer);
int air_listen(uint32_t ip, uint16_t port);
int air_accept(int listener);
bool air_from_reserved_peer(int fd);

// Provided by the VPN service: the name of its interface, at most IFNAMSIZ bytes.
// False while there is none.
bool air_tunnel_name(char *name);
