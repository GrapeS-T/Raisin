<p align="center">
  <img src="./Raisin.svg" width="128" height="128" alt="Raisin Logo" />
</p>

<h1 align="center">Raisin</h1>

<p align="center">
  <b>Декларативный микро-UI-фреймворк на GrapeLang (MandaLang) для плагинов exteraGram и standalone Android APK.</b><br/>
  KDL 2.0 компоненты · Типизированный кодоген (<code>raisin-gen</code>) · <code>RaisinScreen</code> / <code>RaisinRouter</code> IoC · Гранулярная реактивность · 5×/10× Liquid Glass &amp; Blur3 · 0% <code>reflect.Proxy</code>
</p>

---

## Архитектура пакетов

Raisin разделён на независимые пакеты (Dalvik DEX + `.mstub/abi.kdl`), полностью изолированные от компилятора GrapeLang:

| Пакет / каталог | Назначение |
|---|---|
| `packages/raisin-core` (`grapes-t/raisin-core`) | Платформо-независимое ядро (чистый Android SDK, 0 импортов Telegram): `RaisinNode`, `RaisinStyle`, `RaisinValue`, `RaisinStore` (слоты, `computed`, батчинг), `RaisinReconciler` (targeted slot patching + keyed `O(N)` diff), `RaisinScreen`, `RaisinEffectScope`, `RaisinRouter`, `RaisinView`, `RaisinKdl` |
| `packages/raisin-telegram` (`grapes-t/raisin-telegram`) | Бэкенд для **exteraGram / Telegram**: `RaisinSurface` (5×/10× `GlassCaptureSourceCanvas` Blur3 / Liquid Glass, `RaisinHeaderFade` + `headerGlassFactory`), `RaisinTelegramViews`, `RaisinUniversalList`, `RaisinTheme`, `RaisinOverlays`, `RaisinHost`, `RaisinApp`, `RaisinWarmup`, `RaisinAnimations` |
| `packages/raisin-android` (`grapes-t/raisin-android`) | Бэкенд для **standalone Android APK** (без Telegram-стабов): `LinearLayout`/`FrameLayout`/`TextView`/`EditText`/`RecyclerView`, `RenderEffect` blur (API 31+ с фолбэком), `Activity`/`Dialog` хост |
| `grapes-t/raisin` (корень репо) | Umbrella-пакет (`raisin-core` + `raisin-telegram`) для быстрого подключения в плагинах exteraGram |
| `tools/raisin-gen` | Standalone-компилятор `.kdl` → `.manda`: раскрывает `component`, генерирует `<Module>State`, нативный DEX-интерфейс `<Module>Actions` и (опционально) прямое построение `RaisinNode` без `RaisinKdl` в DEX |
| `python/raisin_loader.py` | Загрузчик `RaisinDexRuntime` на `InMemoryDexClassLoader` для Elyx/Python-мостов |

---

## Как разрабатывать на Raisin (Dev Workflow)

### 1. Подключи пакет в `manda.kdl`

Для плагина **exteraGram**:

```kdl
project "MyPlugin" version="0.1.0" {
    sources "src" "gen"
    stubs "E:/MandaLang/stubs/exteragram.mstub"
    output "dist/plugin.dex"
    contracts "guard"
}
```

```cmd
manda add github.com/GrapeS-T/Raisin#main
```

Для **standalone Android APK** (без Telegram): подключи `packages/raisin-core` + `packages/raisin-android` (см. [`examples/android_standalone`](./examples/android_standalone)).

### 2. Настрой `raisin.kdl` для типизированной кодогенерации

```kdl
codegen {
    // Общие компоненты (include "components.kdl") + экраны
    screen "src/main_ui.kdl" out="gen/main_ui_gen.manda" module="MainUiGen" alias="org.example.app"
    // Опционально: direct=#true вырезает парсер/интерпретатор KDL из итогового DEX через DCE
    screen "src/counter_ui.kdl" out="gen/counter_ui_gen.manda" module="CounterUiGen" alias="org.example.app" direct=#true
}
```

Запуск кодогенератора (вызывается в `build.bat` перед `manda build`, пишет файлы только при изменении):

```cmd
raisin-gen raisin.kdl
```

### 3. Опиши переиспользуемые компоненты и экран на KDL 2.0

`src/components.kdl`:
```kdl
component "ActionButton" props="title:String, tapEvent:String, accent:bool=false" {
    glass-pill preset="headerNeutral" radius=22 paddingH=16 paddingV=10 onTap="@tapEvent" pressScale=0.96 ripple=#true {
        text "${title}" size=15 bold=#true color="#FFFFFFFF"
    }
}
```

`src/main_ui.kdl`:
```kdl
include "components.kdl"

state {
    title "Привет, Raisin"
    count 0
}

zstack fillWidth=#true fillHeight=#true {
    scroll id="mainScroll" fillWidth=#true fillHeight=#true padT="sb+76" spacing=12 {
        glass-card preset="neutral" radius=22 padding=18 {
            text "${title}" size=20 bold=#true color="#FFFFFFFF"
            text "Кликов: ${count}" size=15 color="#CCFFFFFF" marT=6
        }
    }

    // 5x downsampled фейд шапки + источник живого Liquid Glass для кнопок поверх контента
    header-fade id="headerFade" target="mainScroll" height="sb+94" overlayAlpha=52 layoutGravity="top"

    hstack fillWidth=#true padL=14 padT="sb+10" padR=14 layoutGravity="top" {
        action-button title="Назад" tapEvent="nav_back"
        spacer
        action-button title="+1" tapEvent="add_one"
    }
}
```

### 4. Напиши экран как `RaisinScreen` со строгими типами

`raisin-gen` сам создаёт `MainUiState` (типизированные `setTitle`/`setCount`/`batch`) и нативный DEX-интерфейс `MainUiActions` (`onNavBack()`, `onAddOne()` — никаких `if event == "..."` и `reflect.Proxy`):

```manda
module MainScreen alias org.example.app

import android.content.Context
import android.view.View
from org.grapesnt.raisin import RaisinApp, RaisinCallbacks.RaisinDocumentSource, RaisinRenderContextBase, RaisinScreen, RaisinView
import .MainUiGen
import .MainUiGen.MainUiActions
import .MainUiGen.MainUiState

class MainScreen extends RaisinScreen implements MainUiActions:
    ui: MainUiState = null
    rv: RaisinView = null
    rc: RaisinRenderContextBase

    init(rc: RaisinRenderContextBase):
        super("Главная", false)
        self.rc = rc

    @override
    sync fn onMount(ctx: Context) -> View:
        self.ui = MainUiGen.state(self.store)
        val doc: RaisinDocumentSource = MainUiGen.buildDocument()
        val view = RaisinView.fromKdl(ctx, doc, self.store, self.rc)
        view.ownsRenderContext = false
        self.rv = view
        MainUiGen.bindActions(view, self)
        // Авто-очищаемая подписка на слот + вычисляемые значения
        self.effectScope.watch(self.store, "count", |v| => {
            val _n = v.asInt(0)
        })
        return view.getView()

    @override
    sync fn onNavBack() -> void:
        self.routerPop()

    @override
    sync fn onAddOne() -> void:
        self.ui.setCount(self.ui.getCount() + 1)

    @override
    sync fn onDispose() -> void:
        if self.rv != null:
            self.rv.dispose()
            self.rv = null
```

`RaisinApp` + `RaisinRouter` автоматически управляют стеком экранов (`push`, `pop`, `replace`, `presentSheet`), системной кнопкой Назад / Predictive Back, сменой темы (`onThemeChanged`) и отменой всех таймеров/анимаций/слушателей через `RaisinEffectScope` при закрытии экрана.

### 5. Проверь и собери `.dex`

```cmd
manda fetch --offline
manda test
manda check
manda build
```

---

## Liquid Glass & Blur3 пресеты (`raisin-telegram`)

- `preset="neutral"` / `"neutralActive"` / `"liquid"` / `"pill"` / `"sheet"` — полноценный 5×-downsampled Liquid Glass (автоматически деградирует в 10× frosted blur или цветную подложку согласно настройкам exteraGram `LiteMode`).
- `preset="headerNeutral"` / `"headerNeutralActive"` / `"header"` / `"headerLiquid"` — кнопки и пилюли в шапке поверх `header-fade`: делят один 5×-downsampled `headerCapture` с фейдом шапки и в реальном времени преломляют прокручиваемый контент под собой.
- `preset="frosted"` / `"neutralFrosted"` — принудительно 10× frosted blur без линзового эффекта.

---

## Примеры и шоукейс

- [`examples/extera_weather`](./examples/extera_weather) — полноценный плагин **ExteraWeather** (3 экрана `WeatherMainScreen` / `WeatherLocationsScreen` / `WeatherSearchScreen`, переиспользуемые компоненты в `weather_components.kdl`, живой H.264 видео-фон, 5×/10× Liquid Glass + живая шапка `headerNeutral`, Circular Reveal и hardware Ripple).
- [`examples/android_standalone`](./examples/android_standalone) — минимальное standalone Android-приложение на `raisin-core` + `raisin-android` + `direct=#true` без зависимостей от Telegram.
- [`showcase/`](./showcase) — GPU-шоукейс ExteraWeather на Android 17.

---

## Сборка всего репозитория

При необходимости задай путь к стабу через `RAISIN_STUB` (по умолчанию `../stubs/exteragram.mstub`) и к компилятору через `MANDA_BIN`.

Windows:
```cmd
build.bat
```

Linux / macOS:
```bash
./build.sh
```

Сборка прогоняет проверки инвариантов (0 запрещённых импортов в `raisin-core`/`raisin-android`, 0 `reflect.Proxy`), все unit-тесты, сборку всех 4 DEX-пакетов и аудит JADX на **0 предупреждений**.
