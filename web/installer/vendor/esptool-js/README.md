# esptool-js

`bundle.js` of [`@espressif/esptool-js`](https://www.npmjs.com/package/@espressif/esptool-js)
0.8.3, unmodified. It writes the flash through the flasher stub of Espressif.

`package-lock.json` lists the packages in the bundle for the vulnerability scanner.
Nothing is installed from it. The bundle is the file `bundle.js` of the package whose
SHA-512 it names. The SHA-256 of the bundle, which `build.py` checks:

    c2e3f3797d9f4f7b070d089ed7f9b07fa0caf87ab50cf284ea9aeeac40efca3d

| Package | License | Text |
| --- | --- | --- |
| esptool-js 0.8.3 | Apache-2.0 | `LICENSE` |
| pako 2.1.0 | MIT and Zlib | `LICENSE-pako`, Zlib notice below |
| atob-lite 2.0.0 | MIT | `LICENSE-atob-lite` |
| esp-flasher-stub 1.5.0 | MIT or Apache-2.0 | `LICENSE-esp-flasher-stub` |

The parts of pako that come from zlib:

> (C) 1995-2013 Jean-loup Gailly and Mark Adler
> (C) 2014-2017 Vitaly Puzrin and Andrey Tupitsin
>
> This software is provided 'as-is', without any express or implied warranty. In no
> event will the authors be held liable for any damages arising from the use of this
> software.
>
> Permission is granted to anyone to use this software for any purpose, including
> commercial applications, and to alter it and redistribute it freely, subject to the
> following restrictions:
>
> 1. The origin of this software must not be misrepresented; you must not claim that you
>    wrote the original software. If you use this software in a product, an
>    acknowledgment in the product documentation would be appreciated but is not required.
> 2. Altered source versions must be plainly marked as such, and must not be
>    misrepresented as being the original software.
> 3. This notice may not be removed or altered from any source distribution.
