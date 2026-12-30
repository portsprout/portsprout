# Portsprout design kit

[![Portsprout product concepts](concepts.jpg)](banner.jpg)

Download the [project ZIP](https://github.com/portsprout/portsprout/archive/refs/heads/main.zip), extract it and open `design/index.html` in a browser. Switch themes, copy colour values, inspect the icons and try the local gateway preview. The kit works offline.

## Identity

Use [the full logo](logo.svg) on light backgrounds and [the inverse](logo-inverse.svg) on dark ones. Leave at least a quarter of the symbol height clear. Below 120 px use [the symbol](mark.svg) alone. Keep its socket open and use at least 24 px for the symbol. Use [the square avatar](avatar.png) for profiles.

| Token | Value | Role |
| --- | --- | --- |
| Signal | `#FF622D` | Brand and primary actions |
| Ink | `#191529` | Type, dark surfaces and text on Signal |
| Lilac | `#B9B2FF` | Secondary controls and highlights |
| Frost | `#F6F5FB` | Light canvas and text on Ink |

## Components

Link [portsprout.css](portsprout.css) and use the `ps` class on the application wrapper. Set `data-ps-theme` to `light` or `dark`. The [live specimen source](index.html) includes buttons, status tags, notices, fields, cards and a device summary. The [12 icons](icons.svg) inherit the current text colour.

```html
<link rel="stylesheet" href="design/portsprout.css">
<div class="ps" data-ps-theme="dark">
  <article class="ps-card">
    <h2 class="ps-title">Bench 01</h2>
    <p class="ps-code">ESP32-C3 SuperMini</p>
    <a class="ps-button" href="design/index.html">Open the kit</a>
  </article>
</div>
```

## Fonts

Space Grotesk Regular and Bold handle text and headings. DM Mono Regular handles addresses and measurements. Both families ship locally with their original licenses under SIL OFL 1.1. Keep the notices for [Space Grotesk](OFL-SpaceGrotesk.txt) and [DM Mono](OFL-DMMono.txt) with the fonts.

## Source and exports

Install the included fonts and run `node design/build.mjs` with Node 18+, Inkscape 1.2+ and ImageMagick 6. Edit [mark.svg](mark.svg) for the symbol and [build.mjs](build.mjs) for layout, icons and wordmarks. Keep [concepts.jpg](concepts.jpg) next to the banner and social SVG files. Use the JPG exports when embedding them online.

The concept image was AI-generated. It illustrates the design direction only. Project assets, code and documentation are available under the [MIT license](../LICENSE). The fonts retain their separate licenses.
