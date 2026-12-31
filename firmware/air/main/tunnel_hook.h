// MIT. Included by lwIP. See air_ip4_input in wireguard.c.
#pragma once
struct pbuf;
struct netif;
int air_ip4_input(struct pbuf *p, struct netif *from);
#define LWIP_HOOK_IP4_INPUT air_ip4_input
