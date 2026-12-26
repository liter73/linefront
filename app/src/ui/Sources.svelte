<script lang="ts">
  import type { SourceInfo } from "../lib/desk";
  import { sentence } from "../lib/format";
  import { CONFIDENCE, tableName, written } from "../lib/tables";

  let { sources }: { sources: SourceInfo[] } = $props();
  let dialog: HTMLDialogElement;

  export const open = () => dialog.showModal();
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="sources-title"
  onclick={(event) => event.target === dialog && dialog.close()}
>
  <div>
    <header>
      <h1 id="sources-title">Источники карты</h1>
      <button onclick={() => dialog.close()}>Закрыть</button>
    </header>
    <dl>
      {#each sources as { table, source, as_of, license, confidence } (table)}
        <dt>{tableName(table)}</dt>
        <dd>
          {sentence(source)}
          <small>Данные на {written(as_of)}, {CONFIDENCE[confidence]}. Лицензия: {license}.</small>
        </dd>
      {/each}
    </dl>
  </div>
</dialog>

<style>
  dialog {
    width: min(720px, 90vw);
    max-height: 84vh;
    padding: 0;
    border: 1px solid var(--ink);
    border-radius: 3px;
    background: var(--paper);
    color: var(--ink);

    &::backdrop {
      background: rgb(29 43 51 / 0.45);
    }
  }

  div {
    padding: 20px 26px 26px;
    user-select: text;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 14px;
  }

  h1 {
    font-size: 22px;
  }

  dt {
    margin-top: 14px;
    font-weight: 600;
  }

  small {
    display: block;
    margin-top: 2px;
    font-size: 13px;
    color: var(--soft);
  }
</style>
