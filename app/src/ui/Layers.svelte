<script lang="ts">
  import type { LayerName, View } from "../lib/view.svelte";
  import { LAYERS } from "../lib/view.svelte";

  let { view, absent }: { view: View; absent: LayerName[] } = $props();
  let open = $state(false);
  let root: HTMLElement;
  const names = $derived((Object.keys(LAYERS) as LayerName[]).filter((name) => !absent.includes(name)));
</script>

<svelte:window
  onpointerdown={(event) => open && !root.contains(event.target as Node) && (open = false)}
  onkeydown={(event) => event.key === "Escape" && (open = false)}
/>

<div class="layers" bind:this={root}>
  <button aria-expanded={open} aria-controls="layers" onclick={() => (open = !open)}>Слои</button>
  {#if open}
    <fieldset id="layers">
      <legend>Что показывать</legend>
      {#each names as name (name)}
        <label><input type="checkbox" bind:checked={view.layers[name]} />{LAYERS[name]}</label>
      {/each}
    </fieldset>
  {/if}
</div>

<style>
  .layers {
    position: relative;
  }

  button {
    height: 36px;
    border-color: var(--ink);
    background: var(--paper);
  }

  fieldset {
    position: absolute;
    top: 40px;
    right: 0;
    display: grid;
    gap: 1px;
    width: max-content;
    margin: 0;
    padding: 8px 14px 10px;
    border: 1px solid var(--ink);
    border-radius: 3px;
    background: var(--paper);
  }

  legend {
    float: left;
    padding: 0 0 4px;
    font-weight: 600;
  }

  label {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 4px 0;
    cursor: pointer;
  }

  input {
    width: 16px;
    height: 16px;
    margin: 0;
    accent-color: var(--ink);
  }
</style>
