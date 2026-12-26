<script lang="ts">
  import type { SourceInfo } from "../lib/desk";
  import { sentence } from "../lib/format";
  import { CONFIDENCE, tableName, written } from "../lib/tables";

  let { sources }: { sources: SourceInfo[] } = $props();
  let dialog: HTMLDialogElement;

  /** Тексты лицензий велики и нужны редко, поэтому читаются по нажатию. */
  let licenses = $state<string | null>(null);

  export const open = () => dialog.showModal();

  async function readLicenses() {
    const answer = await fetch("licenses.txt");
    licenses = answer.ok ? await answer.text() : "Тексты лицензий есть только в собранной программе.";
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="sources-title"
  onclick={(event) => event.target === dialog && dialog.close()}
>
  <div>
    <header>
      <h1 id="sources-title">Источники данных</h1>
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
    <h2>Чужие части программы</h2>
    <p>Окно нарисовано с помощью MapLibre, Svelte и Tauri, шрифт Fira Sans.</p>
    {#if licenses === null}
      <button onclick={readLicenses}>Показать лицензии</button>
    {:else}
      <pre>{licenses}</pre>
    {/if}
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
    padding: 0 26px 26px;
    user-select: text;
  }

  /* Лицензии длинные, а закрыть окно хочется из любого их места. */
  header {
    position: sticky;
    top: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 18px 0 12px;
    background: var(--paper);
  }

  h1 {
    font-size: 22px;
  }

  h2 {
    margin: 26px 0 4px;
    padding-top: 18px;
    border-top: 1px solid var(--rule);
    font-size: 17px;
  }

  div > button {
    margin-top: 10px;
  }

  pre {
    margin: 12px 0 0;
    font: 13px/1.4 var(--narrow);
    white-space: pre-wrap;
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
