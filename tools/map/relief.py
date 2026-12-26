"""Рельеф: средняя высота каждой клетки в метрах. Источник: Copernicus DEM, шаг 90 м."""

from concurrent.futures import ThreadPoolExecutor

import numpy as np
import rasterio
import rasterio.errors
import shapely
from PIL import Image
from rasterio.transform import from_origin
from rasterio.warp import Resampling, reproject

from sources import Sources
from theatre import CELL, CRS, FRAME, HEIGHT, WIDTH, unproject

TILE = "Copernicus_DSM_COG_30_{ns}{lat:02}_00_{ew}{lon:03}_00_DEM"
BUCKET = "/vsicurl/https://copernicus-dem-90m.s3.amazonaws.com"
# Из каждого градуса берётся уменьшенная копия: одна её точка примерно 370 м.
PIXELS = 300
# Высота хранится как целое без знака, поэтому к ней прибавляется 500 м.
SHIFT = 500


def relief(sources: Sources) -> np.ndarray:
    """Высоты всех клеток, север сверху."""
    degrees, transform = _degrees(sources)
    heights = np.zeros((HEIGHT, WIDTH), "float32")
    reproject(
        degrees, heights, src_transform=transform, src_crs="EPSG:4326", dst_crs=CRS,
        dst_transform=from_origin(FRAME.bounds[0], FRAME.bounds[3], CELL, CELL),
        resampling=Resampling.average,
    )
    return heights


def write_relief(path, heights):
    values = np.clip(np.rint(heights) + SHIFT, 0, 65535).astype("uint16")
    Image.fromarray(values).save(path, optimize=True)


def _degrees(sources):
    """Высоты всего театра на сетке в градусах."""
    west, south, east, north = shapely.total_bounds(unproject(shapely.segmentize(FRAME, 50_000)))
    lons, lats = range(int(west), int(east) + 1), range(int(south), int(north) + 1)
    path = sources.cache / "relief.npy"
    if not path.exists():
        print("читаю Copernicus DEM:", len(lons) * len(lats), "листов")
        mosaic = np.zeros((len(lats) * PIXELS, len(lons) * PIXELS), "float32")

        def load(place):
            row, column, lat, lon = place
            tile = _tile(lat, lon)
            mosaic[row * PIXELS :, column * PIXELS :][:PIXELS, :PIXELS] = tile

        places = [
            (row, column, lat, lon)
            for row, lat in enumerate(reversed(lats)) for column, lon in enumerate(lons)
        ]
        with rasterio.Env(GDAL_DISABLE_READDIR_ON_OPEN="EMPTY_DIR"), ThreadPoolExecutor(16) as pool:
            list(pool.map(load, places))
        np.save(path, mosaic)
    transform = from_origin(lons[0], lats[-1] + 1, 1 / PIXELS, 1 / PIXELS)
    return np.load(path), transform


def _tile(lat, lon):
    name = TILE.format(ns="N", lat=lat, ew="E", lon=lon)
    try:
        with rasterio.open(f"{BUCKET}/{name}/{name}.tif") as image:
            return image.read(1, out_shape=(PIXELS, PIXELS), resampling=Resampling.average)
    except rasterio.errors.RasterioIOError as error:
        # Листов без суши в наборе нет: это море.
        if "404" in str(error) or "does not exist" in str(error):
            return 0
        raise
