<script lang="ts"></script>

<!--
  Default wallpaper (Seelen UI 2027) — fluid "flux".
  Reference: https://www.fffuel.co/ffflux/

  Fully dynamic: the gradient stops derive from the user's Windows accent
  (`--system-accent-*` tokens), so it adapts to light/dark and to whatever
  accent the system reports. The flowing filaments come from fractal
  turbulence blurred on one axis and blended back over the gradient with
  `color-dodge`.
-->
<svg
  class="wallpaper-2027"
  viewBox="0 0 1600 900"
  preserveAspectRatio="xMidYMid slice"
  color-interpolation-filters="sRGB"
>
  <defs>
    <linearGradient
      id="flux-gradient"
      gradientTransform="rotate(236, 0.5, 0.5)"
      x1="50%"
      y1="0%"
      x2="50%"
      y2="100%"
    >
      <stop class="flux-stop-from" offset="0%" stop-opacity="1" />
      <stop class="flux-stop-to" offset="100%" stop-opacity="1" />
    </linearGradient>

    <filter
      id="flux-filter"
      x="-20%"
      y="-20%"
      width="140%"
      height="140%"
      filterUnits="objectBoundingBox"
      primitiveUnits="userSpaceOnUse"
      color-interpolation-filters="sRGB"
    >
      <feTurbulence
        type="fractalNoise"
        baseFrequency="0.007 0.003"
        numOctaves="1"
        seed="2"
        stitchTiles="stitch"
        result="turbulence"
      />
      <feGaussianBlur stdDeviation="20 0" in="turbulence" edgeMode="duplicate" result="blur" />
      <!-- Strip the noise's own RGB so the blend only adds luminance: keeps the
           flux a single accent hue instead of introducing stray colors. -->
      <feColorMatrix type="saturate" values="0" in="blur" result="mono" />
      <feBlend mode="color-dodge" in="SourceGraphic" in2="mono" result="blend" />
    </filter>
  </defs>

  <rect width="1600" height="900" fill="url(#flux-gradient)" filter="url(#flux-filter)" />
</svg>

<style>
  .wallpaper-2027 {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
    background-color: var(--system-accent-darkest-color);
  }

  /* Gradient stops set here so dark mode can go a step darker via light-dark(). */
  .flux-stop-from {
    stop-color: var(--system-accent-darkest-color);
  }

  .flux-stop-to {
    stop-color: light-dark(var(--system-accent-color), var(--system-accent-dark-color));
  }
</style>
