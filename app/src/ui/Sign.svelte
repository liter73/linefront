<script lang="ts">
  /** Условный знак: так же, как предмет выглядит на карте. */
  type Kind = "plus" | "minus" | "plus-won" | "minus-won" | "zone" | "front" | "base";
  let { kind }: { kind: Kind } = $props();
</script>

<svg viewBox="0 0 26 14" width="26" height="14" class={kind} aria-hidden="true">
  {#if kind === "front"}
    <path class="plus-edge" d="M1 5.4h24" />
    <path class="minus-edge" d="M1 8.6h24" />
  {:else if kind === "base"}
    <path class="dash" d="M1 7h24" />
  {:else if kind === "zone"}
    <rect class="under" width="26" height="14" rx="1.5" />
    <path class="hatch" d="M-3 14 11 0h4.5L1.5 14zM6 14 20 0h4.5l-14 14zM15 14 29 0v4L19.500 14z" />
  {:else}
    <rect width="26" height="14" rx="1.5" />
  {/if}
</svg>

<style>
  svg {
    flex: none;
    overflow: hidden;
    border-radius: 2px;
  }
  .plus rect,
  .under {
    fill: var(--plus-land);
  }
  .minus rect,
  .hatch {
    fill: var(--minus-land);
  }
  .plus-won rect {
    fill: var(--plus-won);
  }
  .minus-won rect {
    fill: var(--minus-won);
  }
  path {
    fill: none;
    stroke-width: 2.4;
  }
  .hatch {
    stroke: none;
  }
  .plus-edge {
    stroke: var(--plus);
  }
  .minus-edge {
    stroke: var(--minus);
  }
  .dash {
    stroke: var(--ink);
    stroke-width: 1.8;
    stroke-dasharray: 5 3.4;
  }
</style>
