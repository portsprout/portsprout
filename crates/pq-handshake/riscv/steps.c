/* One handshake against itself, split into steps that measure.py calls. */
#include "pq_handshake.h"

pqh_identity alice, bob;
pqh_peer to_bob, to_alice;
pqh_initiator initiator;
pqh_responder responder;
pqh_session alice_session, bob_session;
uint8_t alice_private[32], bob_private[32], psk[32];
uint8_t initiation_random[PQH_INITIATION_RANDOM_LEN];
uint8_t response_random[PQH_RESPONSE_RANDOM_LEN];
uint8_t alice_public[32], bob_public[32], found[32];
uint8_t initiation[PQH_INITIATION_LEN], response[PQH_RESPONSE_LEN];
uint8_t timestamp[12] = {0x40, 0, 0, 0, 1}, seen[12];

_Noreturn void abort(void) { for (;;) __asm__ volatile("ebreak"); }

int32_t step_none(void) { return 0; }
int32_t step_identity(void) { return pqh_identity_init(&alice, alice_private, alice_public); }
int32_t step_identity_bob(void) { return pqh_identity_init(&bob, bob_private, bob_public); }
int32_t step_peer(void) { return pqh_peer_init(&to_bob, &alice, bob_public, psk); }
int32_t step_peer_alice(void) { return pqh_peer_init(&to_alice, &bob, alice_public, psk); }
int32_t step_start(void) {
    return pqh_initiator_start(&initiator, &alice, &to_bob, 11, timestamp, 0,
                               initiation_random, initiation);
}
int32_t step_receive(void) {
    return pqh_responder_receive(&responder, &bob, initiation, sizeof initiation, found);
}
int32_t step_authenticate(void) {
    return pqh_responder_authenticate(&responder, &to_alice, seen);
}
int32_t step_respond(void) {
    return pqh_responder_respond(&responder, 22, response_random, response, &bob_session);
}
int32_t step_finish(void) {
    return pqh_initiator_finish(&initiator, &alice, response, sizeof response, &alice_session);
}
