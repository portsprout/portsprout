# Signed updates for Portsprout Air

A build option of [Portsprout Air](../../firmware/air/README.md) makes the board refuse
updates that are not signed with your key. It uses the app signing of ESP-IDF without
hardware secure boot, so it writes no eFuses.

**Status:** tested in Espressif's QEMU, not on hardware. Have a USB cable at hand for the
first installation.

## What it protects

| Attacker | Without | With |
| --- | --- | --- |
| Controls the reserved peer or its tailnet address, but not the key | Installs any firmware | Installs only images that you signed, not older than the security version |
| Has the key and controls the reserved peer | Installs any firmware | The same |
| Finds a defect that runs code or writes flash | Full control | The same |
| Holds the board | Reads the credentials, installs any firmware | The same |

The signature is RSA-3072 with SHA-256. It is not post-quantum, and ESP-IDF offers no
such scheme for this chip.

## 1. Create a key

Each owner has a key of their own. Create it on an encrypted volume that is attached
only for signing, because the file itself is not encrypted:

```sh
espsecure generate-signing-key -v 2 -s rsa3072 "$KEY_VOLUME/air.pem"
espsecure extract-public-key -v 2 -k "$KEY_VOLUME/air.pem" "$KEY_VOLUME/air-public.pem"
```

Keep a second copy on another encrypted volume, offline. Do not keep the key on the
reserved peer. Whoever takes over that computer would then have both the key and the
access. `espsecure sign-data --hsm` uses a key in a hardware token instead.

## 2. Build and sign

From `firmware/air`, with a separate build directory:

```sh
idf.py -B build/signed -D SDKCONFIG=build/signed/sdkconfig -D IDF_TARGET=esp32c3 \
  -D SDKCONFIG_DEFAULTS="sdkconfig.defaults;sdkconfig.signed" build
espsecure sign-data -v 2 -k "$KEY_VOLUME/air.pem" -o build/air-signed.bin \
  build/signed/portsprout_air.bin
espsecure verify-signature -v 2 -k "$KEY_VOLUME/air-public.pem" build/air-signed.bin
```

The build does not use the key. For the WireGuard image, add `-D AIR_SERVICE=wireguard` and
sign `portsprout_air_wireguard.bin`.

## 3. Install

Write the first signed image to the first slot over USB and select that slot. The
identity and the credentials of the board stay:

```sh
esptool --chip esp32c3 --port "$PORT" write-flash \
  0x10000 build/signed/ota_data_initial.bin 0x20000 build/air-signed.bin
```

Then install a second signed build over the tailnet with `airctl -update`. It replaces
the last unsigned version in flash.

## Security version

`AIR_SECURITY_VERSION` in `main/update.c` is part of every image. Raise it when an older
version must not return, for example after a security fix. The board refuses an image
with a lower number, also without the signature option. Only a signature keeps an
attacker from changing the number.

## Lost or stolen key

The board trusts the key of the version that it runs. A new key cannot be introduced over
the tailnet.

| Event | Action |
| --- | --- |
| Key lost | Create a new one and repeat step 3 over USB |
| Key stolen | The same, soon. Until then remove the access of the reserved peer to TCP port 7777 in the tailnet policy. |
