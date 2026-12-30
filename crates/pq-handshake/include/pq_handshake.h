/*
 * Tailscale's hybrid post-quantum WireGuard handshake,
 * Noise_IKhfs+psk2_25519+MLKEM768_ChaChaPoly_BLAKE2s.
 *
 * Ownership
 *   The caller owns every buffer and struct. Nothing is allocated and no
 *   pointer is kept after a call returns. Buffers of one call must not overlap.
 *   State structs must be initialized memory, for example "= {0}", before the
 *   first call. Do not copy them. Wipe them with pqh_wipe() when done.
 *   There are no locks: use each struct from one task at a time. Identity and
 *   peer are only read after their init call and may be shared.
 *
 * Stack
 *   On riscv32imc at opt-level s, including wiping what was used: 17 KiB for
 *   pqh_initiator_start, 19 KiB for pqh_responder_respond, 26 KiB for
 *   pqh_initiator_finish, 5 KiB for pqh_responder_authenticate and 4 KiB for
 *   the other calls.
 *
 * Randomness
 *   Fill the random buffers from a hardware RNG that is known to be seeded
 *   (on ESP32: Wi-Fi enabled, or bootloader_random_enable()). They are zeroed
 *   by the call, and an all-zero buffer is refused.
 *
 * Results
 *   0 on success, otherwise a negative PQH_ERR code. Do not send any error
 *   detail to the network.
 *
 * Dispatch
 *   The top bit of the 32-bit little-endian type field is Tailscale's retry
 *   flag, so message[3] may be 0x80. Use pqh_inspect() and do not compare the
 *   first four bytes with 1 or 2.
 */
#ifndef PQ_HANDSHAKE_H
#define PQ_HANDSHAKE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PQH_INITIATION_LEN 1348
#define PQH_RESPONSE_LEN 1196
#define PQH_COOKIE_REPLY_LEN 64
#define PQH_INITIATION_RANDOM_LEN 96
#define PQH_RESPONSE_RANDOM_LEN 64

#define PQH_OK 0
#define PQH_ERR_ARGUMENT (-1)       /* null or misaligned pointer */
#define PQH_ERR_LENGTH (-2)
#define PQH_ERR_CLASSICAL (-3)      /* classical size: refuse, never fall back */
#define PQH_ERR_TYPE (-4)
#define PQH_ERR_MAC1 (-5)
#define PQH_ERR_AUTHENTICATION (-6) /* tampering, wrong static key or wrong PSK */
#define PQH_ERR_INVALID_KEY (-7)
#define PQH_ERR_STATE (-8)
#define PQH_ERR_INDEX (-9)
#define PQH_ERR_PEER (-10)
#define PQH_ERR_RANDOM (-11)

#define PQH_KIND_INITIATION 1
#define PQH_KIND_RESPONSE 2

/* Opaque. Contain key material, except for the peer's public key. */
typedef struct { uint32_t opaque[16]; } pqh_identity;
typedef struct { uint32_t opaque[24]; } pqh_peer;
typedef struct { uint32_t opaque[50]; } pqh_initiator;
typedef struct { uint32_t opaque[346]; } pqh_responder;

typedef struct {
    uint32_t kind;
    uint32_t retry;
    uint32_t sender;
    uint32_t receiver; /* 0 in an initiation */
} pqh_header;

typedef struct {
    uint8_t send_key[32];
    uint8_t receive_key[32];
    uint32_t local_index;  /* receiver index in packets sent to this device */
    uint32_t remote_index; /* receiver index in packets sent to the peer */
} pqh_session;

void pqh_wipe(void *memory, size_t len);

/* Checks type and size only. Nothing in the header is authenticated. */
int32_t pqh_inspect(const uint8_t *message, size_t len, pqh_header *header);

/* public_key may be NULL. */
int32_t pqh_identity_init(pqh_identity *identity,
                          const uint8_t private_key[32],
                          uint8_t public_key[32]);

/* psk may be NULL, which means no pre-shared key. Do this once per peer. */
int32_t pqh_peer_init(pqh_peer *peer, const pqh_identity *identity,
                      const uint8_t public_key[32], const uint8_t psk[32]);

/*
 * Creates an initiation with MAC1 set and MAC2 zero. Replaces any handshake in
 * progress. timestamp is TAI64N and must grow for every initiation to a peer,
 * also across restarts. Set retry for retransmissions.
 */
int32_t pqh_initiator_start(pqh_initiator *initiator,
                            const pqh_identity *identity, const pqh_peer *peer,
                            uint32_t local_index, const uint8_t timestamp[12],
                            uint32_t retry,
                            uint8_t random[PQH_INITIATION_RANDOM_LEN],
                            uint8_t message[PQH_INITIATION_LEN]);

/*
 * Consumes the response. On failure the handshake keeps waiting, so forged
 * packets cannot cancel it. On success it is wiped and session is filled.
 */
int32_t pqh_initiator_finish(pqh_initiator *initiator,
                             const pqh_identity *identity,
                             const uint8_t *message, size_t len,
                             pqh_session *session);

/*
 * Incoming initiation, in this order. Any error wipes the state.
 *
 *   receive       Gives the claimed sender. Not authenticated: use it only to
 *                 find the peer. Costs one X25519 operation, so limit the rate.
 *   authenticate  Proves the sender and gives its timestamp. The caller MUST
 *                 drop the message unless the timestamp is greater (memcmp)
 *                 than the last accepted one from this peer.
 *   respond       Creates the response with MAC1 set and the transport keys.
 *                 Do not send data before a valid transport packet arrives.
 */
int32_t pqh_responder_receive(pqh_responder *responder,
                              const pqh_identity *identity,
                              const uint8_t *message, size_t len,
                              uint8_t peer_public_key[32]);
int32_t pqh_responder_authenticate(pqh_responder *responder,
                                   const pqh_peer *peer,
                                   uint8_t timestamp[12]);
int32_t pqh_responder_respond(pqh_responder *responder, uint32_t local_index,
                              uint8_t random[PQH_RESPONSE_RANDOM_LEN],
                              uint8_t message[PQH_RESPONSE_LEN],
                              pqh_session *session);

/*
 * Cookies. mac1 is bytes [len - 32, len - 16) of the last handshake message
 * sent to the peer. A cookie is valid for 120 seconds. After the reply, write
 * MAC2 into the next message. Creating cookie replies is not implemented.
 */
int32_t pqh_open_cookie_reply(const pqh_peer *peer, const uint8_t mac1[16],
                              const uint8_t *reply, size_t len,
                              uint8_t cookie[16]);
int32_t pqh_write_mac2(uint8_t *message, size_t len, const uint8_t cookie[16]);
/* 1 if valid, 0 if not, negative on error. */
int32_t pqh_verify_mac2(const uint8_t *message, size_t len,
                        const uint8_t cookie[16]);

#ifdef __cplusplus
}
#endif

#endif
