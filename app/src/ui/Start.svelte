<script lang="ts">
  import { open as chooseFile } from "@tauri-apps/plugin-dialog";
  import type { SavedWorld, ScenarioInfo, WorldInfo } from "../lib/desk";
  import * as desk from "../lib/desk";
  import { longDate, sentence } from "../lib/format";
  import ukraine from "../pictures/ukraine-2022.webp";
  import banks from "../pictures/two-banks.webp";

  let { onopen }: { onopen: (world: Promise<WorldInfo>) => Promise<void> } = $props();

  /** Что сказать о вложенном сценарии. Картинки сняты с этой же карты. */
  const ABOUT: Record<string, { picture: string; text: string }> = {
    "ukraine-2022": {
      picture: ukraine,
      text: "Настоящая карта: границы, города, дороги и линия, какой она была накануне. Войск в модели ещё нет, поэтому линия пока стоит на месте.",
    },
    "two-banks": {
      picture: banks,
      text: "Придуманная страна с рекой и морем. Наступления заданы заранее, поэтому здесь видно, как линия движется и почему.",
    },
  };

  let scenarios = $state.raw<ScenarioInfo[]>([]);
  let saved = $state.raw<SavedWorld[] | null>(null);
  let busy = $state<string | null>(null);
  let problem = $state<string | null>(null);

  async function guard(work: () => Promise<unknown>) {
    problem = null;
    try {
      await work();
    } catch (error) {
      problem = sentence(String(error));
    }
  }

  guard(async () => {
    scenarios = await desk.scenarios();
    saved = await desk.worlds();
  });

  /** Миры удаляют и переносят в папке, поэтому после возвращения в окно список читается заново. */
  async function refresh() {
    if (busy === null) saved = await desk.worlds().catch(() => saved);
  }

  async function enter(what: string, world: () => Promise<WorldInfo>) {
    busy = what;
    await guard(() => onopen(world()));
    busy = null;
  }

  async function choose() {
    await guard(async () => {
      const path = await chooseFile({
        title: "Открыть мир",
        filters: [{ name: "Мир Linefront", extensions: ["linefront"] }],
      });
      if (path) await enter("Открываю мир", () => desk.open(path));
    });
  }
</script>

<svelte:window onfocus={refresh} />

<main>
  <header>
    <h1>Linefront</h1>
    <p>
      Программа считает мир по дням и показывает на карте, где проходит линия фронта, как она
      сдвинулась и почему. Это модель, а не прогноз: она не предсказывает настоящие события.
    </p>
  </header>

  {#if problem}
    <p class="problem" role="alert">{problem}</p>
  {/if}

  <section aria-labelledby="new">
    <h2 id="new">Новый мир</h2>
    <ul class="sheets">
      {#each scenarios as { key, name } (key)}
        <li>
          <button
            class="sheet"
            disabled={busy !== null}
            onclick={() => enter(`Создаю мир «${name}»`, () => desk.create(key))}
          >
            {#if ABOUT[key]}<div class="frame"><img src={ABOUT[key].picture} alt="" /></div>{/if}
            <strong>{name}</strong>
            <span>{ABOUT[key]?.text}</span>
          </button>
        </li>
      {/each}
    </ul>
  </section>

  <section aria-labelledby="saved">
    <h2 id="saved">Сохранённые миры</h2>
    {#if saved?.length === 0}
      <p class="soft">Здесь появится каждый мир, который вы создадите. Он сохраняется сам.</p>
    {:else if saved}
      <ul class="worlds">
        {#each saved as { path, name, last, problem: broken } (path)}
          <li>
            <button
              disabled={busy !== null || last === null}
              onclick={() => enter(`Открываю мир «${name}»`, () => desk.open(path))}
            >
              <strong>{name}</strong>
              <span>{last === null ? sentence(broken ?? "") : `Посчитан до ${longDate(last)}`}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="files">
      <button disabled={busy !== null} onclick={choose}>Открыть файл</button>
      <button onclick={() => guard(desk.showFolder)}>Показать папку с мирами</button>
    </div>
  </section>

  <p class="busy" role="status">{busy ?? ""}</p>
</main>

<style>
  main {
    height: 100%;
    display: grid;
    grid-template: auto auto minmax(0, 1fr) auto / minmax(0, 1.9fr) minmax(0, 1fr);
    align-content: start;
    gap: 26px 48px;
    max-width: 1240px;
    margin: 0 auto;
    padding: 44px 48px 20px;
  }

  header,
  .problem,
  .busy {
    grid-column: 1 / 3;
  }

  h1 {
    font-size: 40px;
    letter-spacing: -0.02em;
  }

  header p {
    max-width: 68ch;
    margin-top: 8px;
    font-size: 17px;
  }

  h2 {
    margin-bottom: 12px;
    font-size: 19px;
  }

  section {
    display: grid;
    align-content: start;
    min-height: 0;
  }

  .sheets {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 24px;
  }

  button strong,
  button span {
    display: block;
  }

  strong {
    font-weight: 600;
    font-size: 16px;
  }

  span,
  .soft {
    font-weight: 400;
    color: var(--soft);
  }

  .sheet {
    display: block;
    width: 100%;
    padding: 0;
    border: 0;
    background: none;
    text-align: left;

    & img {
      display: block;
      width: 100%;
      aspect-ratio: 4 / 3;
      object-fit: cover;
      outline: 1px solid var(--ink);
    }
    & strong {
      margin-top: 10px;
    }
    &:hover:not(:disabled) strong {
      text-decoration: underline;
      text-underline-offset: 3px;
    }
  }

  /* Рамка листа с километровыми отрезками, как у самой карты. */
  .frame {
    --across: repeating-linear-gradient(90deg, var(--ink) 0 26px, var(--paper) 26px 52px);
    --along: repeating-linear-gradient(var(--ink) 0 26px, var(--paper) 26px 52px);
    padding: 9px;
    background:
      var(--across) 0 3px / 100% 3px no-repeat,
      var(--across) 0 calc(100% - 3px) / 100% 3px no-repeat,
      var(--along) 3px 0 / 3px 100% no-repeat,
      var(--along) calc(100% - 3px) 0 / 3px 100% no-repeat,
      var(--paper);
    outline: 1px solid var(--ink);
  }

  .worlds {
    overflow-y: auto;
    border-block: 1px solid var(--rule);

    & li + li {
      border-top: 1px solid var(--rule);
    }
    & button {
      width: 100%;
      padding: 9px 10px;
      border: 0;
      border-radius: 0;
      background: none;
      text-align: left;

      &:hover:not(:disabled) {
        background: var(--paper);
      }
    }
  }

  .files {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 14px;
  }

  .problem {
    padding: 12px 16px;
    border: 1px solid var(--ink);
    border-left-width: 8px;
    border-radius: 3px;
    background: var(--paper);
    user-select: text;
  }

  .busy {
    min-height: 1.5em;
    font-weight: 500;
  }
</style>
