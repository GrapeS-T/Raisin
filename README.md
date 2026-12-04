# Raisin

Декларативный UI-движок, написанный на **GrapeLang** для проектов на GrapeLang, работающих в среде **exteraGram**.

Пакет: `grapes-t/raisin` · Пространство имён: `org.grapesnt.raisin` · Сборка: Dalvik DEX (`manda.kdl` + `.mstub/abi.kdl`)

## Быстрый старт (новый плагин с GitHub)

1. Создай `manda.kdl` в корне плагина (укажи путь к `exteragram.mstub`):

```kdl
project "MyPlugin" version="0.1.0" {
    sources "src"
    stubs "E:/MandaLang/stubs/exteragram.mstub"
    output "dist/plugin.dex"
    contracts "guard"
}
```

2. Подключи `Raisin` с GitHub (тег `v0.2.2`):

```cmd
manda add github.com/GrapeS-T/Raisin#v0.2.2
```

Либо локально (если репозиторий клонирован рядом):

```cmd
manda add --path ../Raisin
```

3. Напиши модуль плагина в `src/plugin.manda` без Java-импортов через `$`:

```manda
module MyPluginBridge alias org.grapesnt.myplugin

import android.content.Context
from org.grapesnt.raisin import Raisin, RaisinKdl, RaisinStore, KdlNode

object MyPluginBridge:
    const CFG: String = "plugin title=\"My Raisin Plugin\""

    static sync fn openSheet(ctx: Context) -> Object:
        val nodes = RaisinKdl.parse(CFG)
        val first = (nodes != null and nodes.size() > 0) ? (nodes.get(0) as? KdlNode) : null
        val title = first != null ? first.propStr("title", "Raisin") : "Raisin"

        val store: RaisinStore = Raisin.store()
        store.setBool("glass", true)
        store.setInt("count", 1)

        val kdl = "vstack spacing=12 padding=16 { glass-card radius=20 preset=\"sheet\" { text \"Raisin Blur3\" size=18 bold=#true }; section \"Настройки\" { tg-switch-row \"Liquid Glass\" bind=\"glass\" divider=#true; tg-setting-row \"Кликов\" \"${count}\" divider=#false onTap=\"inc:count\" }; button \"Добавить\" filled=#true badge=\"@count\" onTap=\"inc:count\" }"
        val view = Raisin.mountKdl(ctx, kdl, null, store, true)
        return Raisin.showSheet(ctx, view, null, title)
```

4. Проверь и собери `.dex`:

```cmd
manda verify
manda check
manda build
```

Для загрузки собранного `.dex` из Python/Elyx-плагина используй [raisin_loader.py](./python/raisin_loader.py) (`InMemoryDexClassLoader`, без MVEL2).

## Состав фреймворка (`src/`)

| Модуль | Назначение |
|---|---|
| `raisin_api.manda` | Фасад `Raisin` (контейнеры, нативные виджеты, KDL 2.0, Blur3, анимации, micro-warmup) |
| `raisin_host.manda` | `RaisinView`, `RaisinNavigator`, `RaisinSheetHost`, `RaisinChatOverlayHost`, `RaisinAnchoredPopup`, `RaisinNativeHeader` |
| `raisin_surface.manda` | 3-уровневый Liquid Glass / Frosted Blur на базе `Components.blur3` и `GlassFadeBlurredDrawable` (deferred frame-2 capture) |
| `raisin_universal_list.manda` | Декларативный `UniversalRecyclerView` (`RaisinUniversalBuilder` + `DividerStyle`) |
| `raisin_telegram_views.manda` | Фабрика и in-place патчер нативных виджетов Telegram / exteraGram |
| `raisin_reconciler.manda` | Keyed-диффинг `O(N)` (`IdentityHashMap` + reuse `LayoutParams`) и `updateColors()` без повторного layout |
| `raisin_animations.manda` | `RaisinAnim` (`SpringAnimation` + `Material3Tokens` + hardware-layer `popIn`/`popOut`) |
| `raisin_callbacks.manda` / `raisin_callback_scope.manda` | Нативные DEX-интерфейсы (`RaisinEventListener`, `RaisinRenderListener`, `RaisinAnimatorEndListener`) и `RaisinCallbackScope` (0% `java.lang.reflect.Proxy`) |
| `raisin_kdl.manda` / `raisin_kdl_node.manda` | Compile-time & runtime KDL 2.0 (`RaisinKdl`, `KdlCompiledDocument`, `KdlNode`) |
| `raisin_warmup.manda` | `RaisinWarmup`: инкрементальный `IdleHandler` микро-прогрев (<= 2–3 ms/тик, LiteMode/BatterySaver-aware) |
| `raisin_state.manda` | Реактивное хранилище `RaisinStore` (слоты, батчинг, таймеры, события) |
| `raisin_theme.manda` | `RaisinTheme` резолвер токенов `Theme.getColor` / `ExteraConfig` |
| `raisin_overlays.manda` | `ItemOptions`, `BulletinFactory`, `AlertDialog`, `PopupUtils` |
| `raisin_node.manda` / `raisin_style.manda` / `raisin_value.manda` / `raisin_debug.manda` | Дерево узлов, стили, динамические значения и профайлер `RaisinDebug` |
| `python/raisin_loader.py` | Загрузчик `RaisinDexRuntime` на `InMemoryDexClassLoader` |

## Шоукейс и примеры

- [`showcase/`](./showcase) — **ExteraWeather Live GPU Showcase** (скриншоты и GIF с Android 17 GPU).
- [`examples/extera_weather`](./examples/extera_weather) — Исходники, конфиг `weather_config.kdl`, декларативный экран [`weather_ui.kdl`](./examples/extera_weather/manda_src/weather_ui.kdl) (KDL 2.0: `glass-card`, `glass-pill`, `header-fade`, `each`, `gradient`, `input`, `image`) и сборка `.elyx` плагина **ExteraWeather**.

## Сборка фреймворка

При необходимости задай путь к стабу через `RAISIN_STUB` (по умолчанию `../stubs/exteragram.mstub`) и к компилятору через `MANDA_BIN`.

Windows:
```cmd
build.bat
```

Linux / macOS:
```bash
./build.sh
```
