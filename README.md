# Raisin (`package "grapesnt/raisin"`, `org.grapesnt.raisin`)

Декларативный UI-фреймворк для Android и плагинов **exteraGram / Telegram** на языке **GrapeLang (MandaLang)**.

Компилируется напрямую в Dalvik DEX (`manda.kdl` + `.mstub/abi.kdl`) с кросс-модульным DCE, zero-comment кодом и нулём предупреждений JADX.

## Подключение

```powershell
manda add --name grapesnt/raisin --path ../..
```

Импорт в `.manda`:

```manda
from org.grapesnt.raisin import Raisin, RaisinHost, RaisinSurface
```

## Состав фреймворка (`src/`)

| Модуль | Назначение |
|---|---|
| `raisin_api.manda` | Фасад `Raisin` (контейнеры, нативные виджеты, KDL/DSL, Blur3, анимации) |
| `raisin_host.manda` | `RaisinView`, `RaisinNavigator`, `RaisinSheetHost`, `RaisinChatOverlayHost`, `RaisinAnchoredPopup`, `RaisinNativeHeader` |
| `raisin_surface.manda` | 3-уровневый Liquid Glass / Frosted Blur на базе `Components.blur3` и `GlassFadeBlurredDrawable` |
| `raisin_universal_list.manda` | Декларативный `UniversalRecyclerView` (`RaisinUniversalBuilder` + `DividerStyle`) |
| `raisin_telegram_views.manda` | Фабрика и in-place патчер нативных виджетов Telegram / exteraGram |
| `raisin_reconciler.manda` | Keyed-диффинг и `updateColors()` без повторного layout |
| `raisin_animations.manda` | `RaisinAnim` (`SpringAnimation` + `Material3Tokens` + hardware-layer `popIn`/`popOut`) |
| `raisin_callbacks.manda` | `RaisinCallbackScope` и `makeProxy` поверх `MandaBridge.createProxy` |
| `raisin_kdl.manda` | Парсер и компилятор KDL 2.0 (`RaisinKdl`, `KdlParser`, `KdlNode`) |
| `raisin_dsl.manda` | Лексер, парсер и рантайм `.raisin` DSL (`RaisinDocument`) |
| `raisin_state.manda` | Реактивное хранилище `RaisinStore` (слоты, батчинг, таймеры, события) |
| `raisin_theme.manda` | `RaisinTheme` резолвер токенов `Theme.getColor` / `ExteraConfig` |
| `raisin_overlays.manda` | `ItemOptions`, `BulletinFactory`, `AlertDialog`, `PopupUtils` |
| `raisin_node.manda` / `raisin_style.manda` / `raisin_value.manda` / `raisin_debug.manda` | Дерево узлов, стили, динамические значения и профайлер `RaisinDebug` |
| `python/raisin_loader.py` | Загрузчик `RaisinDexRuntime` на `InMemoryDexClassLoader` |

## Шоукейс и примеры

- [`showcase/`](./showcase) — **ExteraWeather Live GPU Showcase** (скриншоты и GIF с Android 17 GPU).
- [`examples/extera_weather`](./examples/extera_weather) — Исходники, конфиг `weather_config.kdl` и сборка `.elyx` плагина **ExteraWeather**.

## Сборка фреймворка

Windows:
```cmd
build.bat
```

Linux / macOS:
```bash
./build.sh
```
