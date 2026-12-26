"""Исходные данные. Каждый файл скачивается один раз и остаётся в папке кеша."""

import os
import shutil
import urllib.request
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.dataset as ds
import pyarrow.fs as fs
import pyarrow.parquet as pq
import shapely

from theatre import DEGREES, project

OVERTURE = "overturemaps-us-west-2/release/2026-12-16.0"
VIINA = "https://raw.githubusercontent.com/zhukovyuri/VIINA/c9106bed31eb8a1cdddc01975def9e20adde92a7/Data"


class Sources:
    def __init__(self, cache: Path):
        self.cache = cache
        cache.mkdir(parents=True, exist_ok=True)

    def file(self, url: str) -> Path:
        path = self.cache / url.rsplit("/", 1)[1]
        if not path.exists():
            print("скачиваю", url)
            part = path.with_suffix(".part")
            with urllib.request.urlopen(url) as answer, open(part, "wb") as out:
                shutil.copyfileobj(answer, out)
            part.rename(path)
        return path

    def overture(self, name: str, theme: str, kind: str, columns: list[str], only) -> pa.Table:
        """Строки Overture Maps внутри прямоугольника театра, для которых верно условие `only`."""
        path = self.cache / f"{name}.parquet"
        if not path.exists():
            print("читаю Overture Maps:", name)
            west, south, east, north = DEGREES
            box = (
                (pc.field("bbox", "xmin") < east)
                & (pc.field("bbox", "xmax") > west)
                & (pc.field("bbox", "ymin") < north)
                & (pc.field("bbox", "ymax") > south)
            )
            # Прокси берётся из окружения: библиотека Amazon сама его не читает.
            store = fs.S3FileSystem(
                anonymous=True, region="us-west-2", proxy_options=os.environ.get("HTTPS_PROXY")
            )
            data = ds.dataset(f"{OVERTURE}/theme={theme}/type={kind}/", filesystem=store)
            part = path.with_suffix(".part")
            scanner = data.scanner(columns=columns, filter=box & only, fragment_readahead=8)
            with pq.ParquetWriter(part, scanner.projected_schema, compression="zstd") as out:
                for batch in scanner.to_batches():
                    if batch.num_rows:
                        out.write_batch(batch)
            part.rename(path)
        return pq.read_table(path)


def russian(names: dict | None) -> str | None:
    """Русское название из записи Overture, а если его нет, основное."""
    if not names:
        return None
    return dict(names["common"] or []).get("ru") or names["primary"]


def shapes_of(table: pa.Table, detail: float = 5e-4) -> np.ndarray:
    """Фигуры таблицы в метрах от центра. Подробности мельче `detail` градуса отбрасываются.

    Таблица читается частями: целиком в исходной точности она не помещается в память.
    """
    parts = []
    for batch in table.select(["geometry"]).to_batches(max_chunksize=5000):
        shapes = shapely.from_wkb(batch["geometry"].to_numpy(zero_copy_only=False))
        parts.append(project(shapely.simplify(shapes, detail, preserve_topology=False)))
    return np.concatenate(parts)
