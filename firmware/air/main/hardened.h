// MIT. The hardened profile. See docs/architecture/hardened-profile.md.
#pragma once
#include <stdbool.h>

// Opens the settings, but only on a chip that has all protections.
void air_hardened_start(void);
// 0, or the state to report instead: the board then has no settings, and accepts the reset only.
int air_blocked(void);
// Whether somebody holds the BOOT button.
bool air_button(void);
// Erases all settings and restarts. Returns only if it cannot.
void air_hardened_reset(void);
