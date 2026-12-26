<script lang="ts">
  import { number } from "../lib/format";
  import { rulerFor } from "../lib/ruler";

  let { zoom }: { zoom: number } = $props();
  const ruler = $derived(rulerFor(zoom, 210));
  const step = $derived(ruler.width / ruler.segments);
</script>

<!-- Линейка повторяет рамку листа: светлые и тёмные отрезки. -->
<svg
  width={ruler.width + 34}
  height="26"
  role="img"
  aria-label={`Масштаб: отрезок ${number(ruler.km)} км`}
>
  <g transform="translate(8 0)">
    <rect class="paper" x="-0.5" y="15.500" width={ruler.width + 1} height="7" />
    {#each { length: ruler.segments }, i (i)}
      {#if i % 2 === 0}<rect class="ink" x={i * step} y="17" width={step} height="4" />{/if}
    {/each}
    <text x="0" y="11">0</text>
    <text x={step} y="11">{number(ruler.km)}</text>
    <text class="last" x={ruler.width + 22} y="11">{number(ruler.km * ruler.segments)} км</text>
  </g>
</svg>

<style>
  svg {
    display: block;
    background: rgb(242 244 241 / 0.86);
  }
  .paper {
    fill: var(--paper);
    stroke: var(--ink);
  }
  .ink {
    fill: var(--ink);
  }
  text {
    font: 500 12px var(--narrow);
    fill: var(--ink);
    text-anchor: middle;

    &.last {
      text-anchor: end;
    }
  }
</style>
