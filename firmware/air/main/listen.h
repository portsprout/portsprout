// MIT. Sockets of the test service.
#pragma once
#include <stdbool.h>
#include <stdint.h>

int air_listen(uint32_t ip, uint16_t port);
int air_accept(int listener);
// The tunnel address of the client, 0 if it is unknown.
uint32_t air_peer_address(int fd);

// Provided by the VPN service: the name of its interface, at most IFNAMSIZ bytes.
// False while there is none.
bool air_tunnel_name(char *name);
