// lwIP for the host test, with the settings that matter for the test service as
// in ESP-IDF: routing by source address, and one receive queue per socket.
#pragma once
#define NO_SYS 0
#define SYS_LIGHTWEIGHT_PROT 1
#define LWIP_TCPIP_CORE_LOCKING 1
#define LWIP_COMPAT_MUTEX 0
#define MEM_LIBC_MALLOC 1
#define MEMP_MEM_MALLOC 1
#define MEM_ALIGNMENT 8
#define LWIP_IPV4 1
#define LWIP_IPV6 0
#define LWIP_ARP 0
#define LWIP_ETHERNET 0
#define LWIP_NETIF_LOOPBACK 1
#define LWIP_HAVE_LOOPIF 1
#define LWIP_SOCKET 1
#define LWIP_NETCONN 1
#define LWIP_SO_RCVTIMEO 1
#define LWIP_SO_SNDTIMEO 1
#define LWIP_TCP_KEEPALIVE 1
#define LWIP_STATS 0
#define TCP_MSS 1440
#define TCP_SND_BUF (4 * TCP_MSS)
#define TCP_WND (4 * TCP_MSS)
#define TCPIP_MBOX_SIZE 32
#define DEFAULT_TCP_RECVMBOX_SIZE 6
#define DEFAULT_ACCEPTMBOX_SIZE 6
#define TCPIP_THREAD_STACKSIZE 0
#define TCPIP_THREAD_PRIO 1
#define DEFAULT_THREAD_STACKSIZE 0
#define CHECKSUM_CHECK_IP 0
#define CHECKSUM_CHECK_TCP 0

struct netif;
struct ip4_addr;
struct netif *route_by_source(const struct ip4_addr *src, const struct ip4_addr *dst);
#define LWIP_HOOK_IP4_ROUTE_SRC(src, dst) route_by_source(src, dst)
