# Raisin Showcase — ExteraWeather

Официальный шоукейс фреймворка **Raisin (`grapesnt/raisin`)** — реальный плагин погоды **[ExteraWeather](../examples/extera_weather)** для **exteraGram**, написанный на **GrapeLang (MandaLang)** без XML и Gradle.

## Возможности в продакшн-примере

- **Нативный Liquid Glass (`Components.blur3`) + прогрессивный фейд хедера (`GlassFadeBlurredDrawable`)** с трекингом скролла (`-scrollY`) и `±240dp` overscan-полосой.
- **Живой Open-Meteo Forecast + Air Quality + Geocoding API** с кэшированием по регионам (`SharedPreferences` + in-memory LRU).
- **9 анимированных 60fps видео-сцен** с плавным 740ms A/B `TextureView` dissolve и мгновенным JPG-постером при открытии.
- **KDL 2.0 конфиг** ([`weather_config.kdl`](../examples/extera_weather/manda_src/weather_config.kdl)), загружаемый через `RaisinKdl.KdlParser` и `comptime embed`.
- **Пружины `RaisinAnim` и `RaisinCallbacks.makeProxy`** без MVEL2 (загрузка через `DexClassLoader` / `InMemoryDexClassLoader`).

## Живые кадры с Android 17 (API 37 GPU)

| Главный экран (живой Open-Meteo + Blur3) | Прогрессивный фейд хедера при скролле | Выбор локаций поверх видео |
| :---: | :---: | :---: |
| ![Live Weather](./media/weather_v3_live_api.png) | ![Header Blur Fade](./media/weather_v4_header_fade.png) | ![Location Picker](./media/weather_v3_locations.png) |

| Живой поиск городов (Open-Meteo Geocoding) | Плавная навигация: Локации + Поиск + Смена погоды (GIF) |
| :---: | :---: |
| ![City Search](./media/weather_v3_search.png) | ![Locations Search Flow](./media/weather_v3_locations_search_flow.gif) |

## Сборка шоукейс-плагина

Windows:
```cmd
cd ../examples/extera_weather
build.bat
```

Linux / macOS:
```bash
cd ../examples/extera_weather
./build.sh
```
