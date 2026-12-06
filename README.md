<p align="center">
  <img src="./Raisin.svg" width="128" height="128" alt="Raisin Logo" />
</p>

<h1 align="center">Raisin</h1>

<p align="center">
  <b>Declarative UI engine written in GrapeLang for GrapeLang projects running inside exteraGram.</b><br/>
  KDL 2.0 компоненты · Типизированный кодоген (<code>raisin-gen</code>) · KDL-локализация (<code>RaisinI18n</code> + Elyx) · <code>RaisinScreen</code> / <code>RaisinRouter</code> IoC · 5×/10× Liquid Glass &amp; Blur3 · 0% <code>reflect.Proxy</code>
</p>

---

## Архитектура пакетов

Пакет `grapes-t/raisin` (пространство имён `org.grapesnt.raisin`, Dalvik DEX + `.mstub/abi.kdl`), полностью отделённый от компилятора GrapeLang:

| Пакет / каталог | Назначение |
|---|---|
| `packages/raisin-core` (`grapes-t/raisin-core`) | Ядро фреймворка (0 импортов Telegram): `RaisinNode`, `RaisinStyle`, `RaisinValue`, `RaisinStore` (слоты, `computed`, батчинг), `RaisinReconciler` (targeted slot patching + keyed `O(N)` diff), `RaisinScreen`, `RaisinEffectScope`, `RaisinRouter`, `RaisinView`, `RaisinKdl`, **`RaisinI18n`** |
| `packages/raisin-telegram` (`grapes-t/raisin-telegram`) | Нативный рендерер и хост **exteraGram / Telegram**: `RaisinSurface` (5×/10× `GlassCaptureSourceCanvas` Blur3 / Liquid Glass, `RaisinHeaderFade` + `headerGlassFactory`), `RaisinTelegramViews`, `RaisinUniversalList`, `RaisinTheme`, `RaisinOverlays`, `RaisinHost`, `RaisinApp` (Predictive Back + автосинк `LocaleController`), `RaisinWarmup`, `RaisinAnimations` |
| `grapes-t/raisin` (корень репо) | Umbrella-пакет (`raisin-core` + `raisin-telegram`) для подключения в плагинах exteraGram |
| `tools/raisin-gen` | Standalone-компилятор `.kdl` → `.manda`: раскрывает `component`, генерирует `<Module>State`, нативный DEX-интерфейс `<Module>Actions`, опциональный `direct=#true` и компилирует KDL-локали (`locales`) с автоэкспортом `strings_<lang>.json` для Elyx |
| `python/raisin_loader.py` | Загрузчик `RaisinDexRuntime` на `InMemoryDexClassLoader` для Elyx-плагинов |

---

## Как разрабатывать плагин с Raisin

### 1. Подключи пакет в `manda.kdl`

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

### 2. Настрой `raisin.kdl` (UI + локализация)

```kdl
raisin-gen package="org.example.myplugin" {
    // Компилирует locales/*.kdl -> типизированный AppL10n.manda + JSON для Elyx (metainfo.yml / Python)
    locales "locales" out="gen/app_l10n_gen.manda" module="AppL10n" fallback="en" elyx-out="MyPlugin/locales"
    gen "src/main_ui.kdl" out="gen/main_ui_gen.manda" mode="ui" module="MainUiGen"
}
```

Запуск кодогенератора (вызывается в `build.bat` перед `manda build`, пишет только при изменениях):

```cmd
raisin-gen --config raisin.kdl
```

### 3. Локализация через `.kdl` (совместимая с Elyx)

Просто складывай `.kdl` файлы переводов в `locales/` (`strings_en.kdl`, `strings_ru.kdl`, `strings_de.kdl`, ...):

`locales/strings_ru.kdl`:
```kdl
locale "ru" {
    plugin_description "Мой плагин на Raisin"
    title "Настройки"
    done "Готово"
    greeting "Привет, {name}!"
    // Плюрализация (славянские 3 формы + en 2 формы, как в Elyx Strings.pluralize)
    days_forms "день" "дня" "дней"
}
```

- **Прямо в UI `.kdl`**: используй `${t.title}` в тексте или `@t.search_placeholder` в пропсах — `RaisinKdl` автоматически резолвит строку через `RaisinI18n` по текущему языку exteraGram (`LocaleController`) с фолбэком `active → en → key`.
- **Из GrapeLang-кода**: `AppL10n.register()` + типизированные методы `AppL10n.title()`, `AppL10n.greeting("Алиса")`, `AppL10n.daysForms(5)` (`"5 дней"`).
- **Для Elyx (`meta.yml` / `main.py`)**: опция `elyx-out="MyPlugin/locales"` автоматически выгружает `strings_en.json`, `strings_ru.json` из тех же `.kdl` файлов — один источник правды без ручного дублирования YAML/JSON.
- **Динамическая загрузка в рантайме**: `Raisin.loadLocaleDir(path)` / `Raisin.loadLocaleFile(path)` / `Raisin.loadLocaleKdl("ru", src)` / `Raisin.setLocale("en")`.

### 4. Компоненты и экраны на KDL 2.0

`src/components.kdl`:
```kdl
component "HeaderButton" props="title:String, tapEvent:String" {
    glass-pill preset="headerNeutral" radius=22 paddingH=16 paddingV=10 onTap="@tapEvent" pressScale=0.96 ripple=#true {
        text "${title}" size=15 bold=#true color="#FFFFFFFF"
    }
}
```

`src/main_ui.kdl`:
```kdl
include "components.kdl"

state {
    count 0
}

zstack fillWidth=#true fillHeight=#true {
    scroll id="mainScroll" fillWidth=#true fillHeight=#true padT="sb+76" spacing=12 {
        glass-card preset="neutral" radius=22 padding=18 {
            text "${t.title}" size=20 bold=#true color="#FFFFFFFF"
            text "Кликов: ${count}" size=15 color="#CCFFFFFF" marT=6
        }
    }

    // 5x downsampled фейд шапки + живой источник Liquid Glass для кнопок поверх скролла
    header-fade id="headerFade" target="mainScroll" height="sb+94" overlayAlpha=52 layoutGravity="top"

    hstack fillWidth=#true padL=14 padT="sb+10" padR=14 layoutGravity="top" {
        header-button title="${t.done}" tapEvent="nav_back"
        spacer
        header-button title="+1" tapEvent="add_one"
    }
}
```

### 5. Логика в `RaisinScreen` + `RaisinApp` / `RaisinRouter`

```manda
module MainScreen alias org.example.myplugin

import android.content.Context
import android.view.View
from org.grapesnt.raisin import RaisinCallbacks.RaisinDocumentSource, RaisinRenderContextBase, RaisinScreen, RaisinView
import .AppL10n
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
        AppL10n.register()
        self.ui = MainUiGen.state(self.store)
        val doc: RaisinDocumentSource = MainUiGen.buildDocument()
        val view = RaisinView.fromKdl(ctx, doc, self.store, self.rc)
        view.ownsRenderContext = false
        self.rv = view
        MainUiGen.bindActions(view, self)
        return view.getView()

    @override
    sync fn onNavBack() -> void:
        self.routerPop()

    @override
    sync fn onAddOne() -> void:
        self.ui.setCount(self.ui.getCount() + 1)
```

`RaisinApp` + `RaisinRouter` берут на себя стек навигации (`push`/`pop`/`replace`/`presentSheet`), Predictive Back, автосинк локали Telegram (`LocaleController`), живую смену темы (`onThemeChanged`) и авто-отмену всех таймеров/анимаций/слушателей через `RaisinEffectScope`.

---

## Liquid Glass & Blur3 пресеты (`raisin-telegram`)

- `preset="neutral"` / `"neutralActive"` / `"liquid"` / `"pill"` / `"sheet"` — полноценный 5×-downsampled Liquid Glass (автоматически подстраивается под `LiteMode` / настройки exteraGram).
- `preset="headerNeutral"` / `"headerNeutralActive"` / `"header"` / `"headerLiquid"` — кнопки и пилюли поверх `header-fade`: делят с ним один 5×-downsampled `headerCapture` и в реальном времени преломляют скроллящийся контент под собой.
- `preset="frosted"` / `"neutralFrosted"` — принудительно 10× frosted blur без линзы.

---

## Примеры и шоукейс

- [`examples/extera_weather`](./examples/extera_weather) — полноценный Elyx-плагин **ExteraWeather**: 3 экрана (`WeatherMainScreen` / `WeatherLocationsScreen` / `WeatherSearchScreen`), переиспользуемые компоненты `weather_components.kdl`, KDL-локализация `manda_src/locales/strings_{en,ru}.kdl` → `WeatherL10n` + Elyx `ExteraWeather/locales/strings_{en,ru}.json`, живые зацикленные H.264 видео-фоны, 5×/10× Liquid Glass + живая шапка `headerNeutral`, Circular Reveal и hardware Ripple.
- [`showcase/`](./showcase) — GPU-шоукейс ExteraWeather на Android 17.

---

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

Сборка проверяет инварианты (0 запрещённых импортов в `raisin-core`, 0 `reflect.Proxy`), прогоняет все unit-тесты, собирает `raisin-core.dex`, `raisin-telegram.dex`, umbrella `raisin.dex` и выполняет аудит JADX на **0 предупреждений**.
