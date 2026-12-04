import builtins
import hashlib
import os
import traceback
from typing import Any, List

from android_utils import log as app_log, run_on_ui_thread
from base_plugin import BasePlugin
from dalvik.system import DexClassLoader
from elyx import assets, strings
from java import jarray, jbyte, jclass
from java.io import File
from java.lang import Class as JClass, Object as JObject
from java.nio import ByteBuffer
from ui.settings import Divider, Header, Text

BRIDGE_CLASS = "org.grapesnt.weather.ExteraWeatherBridge"
GLOBAL_STATE_KEY = "_extera_weather_runtime_state"
SCENES = ("clear_day", "clear_night", "cloudy", "overcast", "fog", "drizzle", "rain", "snow", "thunder")
MEDIA_FILES = tuple((f"video/weather_{k}{ext}", f"weather_{k}{ext}") for k in SCENES for ext in ("_loop.mp4", "_poster.jpg"))


def _fmt_err(e: Exception) -> str:
    cause = getattr(e, "getCause", lambda: None)()
    return f"{type(e).__name__}: {e}" + (f" | cause={cause}" if cause is not None else "")


def _cleanup_previous_bridge(logger=None):
    prev = getattr(builtins, GLOBAL_STATE_KEY, None)
    if prev is None:
        return
    try:
        inst, method = prev if isinstance(prev, tuple) and len(prev) == 2 else (None, prev)
        if method is not None:
            method.invoke(inst, jarray(JObject)([]))
    except Exception as e:
        if logger:
            logger.warning(f"Previous bridge cleanup notice: {e}")
    setattr(builtins, GLOBAL_STATE_KEY, None)


class ExteraWeatherPlugin(BasePlugin):
    def __init__(self):
        super().__init__()
        self.ctx = None
        self._dex_loader = None
        self._bridge_cls = None
        self._m_on_unload = None
        self._m_open_weather = None
        self._load_gen = 0

    def on_plugin_load(self):
        try:
            from org.telegram.messenger import ApplicationLoader

            self.ctx = ApplicationLoader.applicationContext
            if not self.ctx:
                self.logger.error("ApplicationContext is null, aborting")
                return

            self._load_gen += 1
            gen = self._load_gen

            loader = self._create_dex_loader(self._read_asset_bytes("dex/classes.dex"), self.ctx.getClassLoader())
            bridge_cls = loader.loadClass(BRIDGE_CLASS)
            obj_cls, str_cls = JClass.forName("java.lang.Object"), JClass.forName("java.lang.String")

            m_on_load = bridge_cls.getMethod("onLoad", jarray(JClass)([obj_cls, str_cls, str_cls]))
            m_on_unload = bridge_cls.getMethod("onUnload", jarray(JClass)([]))
            m_open_weather = bridge_cls.getMethod("openWeatherFromPython", jarray(JClass)([]))

            media_dir = self._deploy_media_assets()
            drawer_title = str(strings("drawer_title") or "Погода")
            ctx_ref = self.ctx

            def _attach():
                if self._load_gen != gen:
                    return
                try:
                    self._unload_sync()
                    _cleanup_previous_bridge(self.logger)
                    self._dex_loader, self._bridge_cls = loader, bridge_cls
                    self._m_on_unload, self._m_open_weather = m_on_unload, m_open_weather
                    m_on_load.invoke(None, jarray(JObject)([ctx_ref, media_dir, drawer_title]))
                    setattr(builtins, GLOBAL_STATE_KEY, (None, m_on_unload))
                    app_log("[exteraWeather] loaded OK")
                except Exception:
                    app_log(f"[exteraWeather] UI attach error:\n{traceback.format_exc()}")

            run_on_ui_thread(_attach)
            self.logger.info(strings("loaded"))
        except Exception:
            self.logger.error(f"Failed to load exteraWeather:\n{traceback.format_exc()}")
            app_log(f"[exteraWeather] Failed to load:\n{traceback.format_exc()}")
            raise

    def on_plugin_unload(self):
        self._load_gen += 1
        run_on_ui_thread(lambda: (self._unload_sync(), _cleanup_previous_bridge(self.logger)))
        self.ctx = None
        self.logger.info(strings("unloaded"))

    def _unload_sync(self):
        if self._m_on_unload is not None:
            try:
                self._m_on_unload.invoke(None, jarray(JObject)([]))
            except Exception as e:
                self.logger.warning(f"Unload notice: {e}")
        self._bridge_cls = self._dex_loader = self._m_on_unload = self._m_open_weather = None

    def _open_weather_clicked(self, _view=None):
        if self._m_open_weather is None:
            return

        def _launch():
            try:
                self._m_open_weather.invoke(None, jarray(JObject)([]))
            except Exception as e:
                app_log(f"[exteraWeather] open error: {_fmt_err(e)}")

        run_on_ui_thread(_launch)

    def _open_nav_settings_clicked(self, _view=None):
        def _launch():
            try:
                frag = jclass("org.telegram.ui.LaunchActivity").getSafeLastFragment()
                if frag is not None:
                    frag.presentFragment(jclass("com.exteragram.messenger.preferences.appearance.AppNavigationPreferencesActivity")())
            except Exception as e:
                app_log(f"[exteraWeather] open nav settings error: {_fmt_err(e)}")

        run_on_ui_thread(_launch)

    def create_settings(self) -> List[Any]:
        return [
            Header(text=strings("settings_header")),
            Text(text=strings("open_weather"), icon="menu_day_mode_solar", on_click=self._open_weather_clicked),
            Text(text=strings("open_nav_settings"), icon="msg_settings_solar", on_click=self._open_nav_settings_clicked),
            Divider(text=strings("divider_drawer_hint")),
        ]

    def _read_asset_bytes(self, rel_path: str) -> bytes:
        try:
            asset = assets.get(rel_path)
            if asset is not None:
                if getattr(asset, "path", None) and os.path.exists(str(asset.path)):
                    with open(str(asset.path), "rb") as f:
                        if data := f.read():
                            return data
                if hasattr(asset, "content_bytes") and (data := asset.content_bytes()):
                    return bytes(data)
        except Exception:
            pass

        candidates = []
        if this_file := globals().get("__file__"):
            candidates.append(os.path.abspath(os.path.join(os.path.dirname(str(this_file)), "..", "res", *rel_path.split("/"))))
        if self.ctx is not None:
            candidates.append(os.path.join(str(self.ctx.getFilesDir().getAbsolutePath()), "plugins", "ElyxPlugins", "extera_weather", "ExteraWeather", "res", *rel_path.split("/")))
        for path in candidates:
            if os.path.exists(path):
                with open(path, "rb") as f:
                    if data := f.read():
                        return data
        raise FileNotFoundError(f"Could not find bundled asset: {rel_path}")

    def _deploy_media_assets(self) -> str:
        out_dir = os.path.join(str(self.ctx.getFilesDir().getAbsolutePath()), "extera_weather_media")
        os.makedirs(out_dir, exist_ok=True)
        marker = os.path.join(out_dir, ".media_v3_60fps.ok")
        if os.path.exists(marker) and all(os.path.exists(os.path.join(out_dir, fn)) and os.path.getsize(os.path.join(out_dir, fn)) >= 1024 for _, fn in MEDIA_FILES):
            return out_dir

        all_ok = True
        for rel_path, filename in MEDIA_FILES:
            dest = os.path.join(out_dir, filename)
            try:
                raw = self._read_asset_bytes(rel_path)
                if not os.path.exists(dest) or os.path.getsize(dest) != len(raw):
                    with open(dest, "wb") as f:
                        f.write(raw)
                    os.chmod(dest, 0o644)
            except Exception as e:
                all_ok = False
                app_log(f"[exteraWeather] media deploy warning for {rel_path}: {e}")
        if all_ok:
            try:
                with open(marker, "w") as mf:
                    mf.write("ok")
            except Exception:
                pass
        return out_dir

    def _create_dex_loader(self, dex_bytes: bytes, parent_loader):
        try:
            InMemoryDexClassLoader = jclass("dalvik.system.InMemoryDexClassLoader")
            buf = ByteBuffer.allocateDirect(len(dex_bytes))
            buf.put(jarray(jbyte)(dex_bytes))
            buf.position(0)
            return InMemoryDexClassLoader(buf, parent_loader)
        except Exception as e:
            self.logger.warning(f"InMemoryDexClassLoader fallback: {e}")
        return DexClassLoader(self._deploy_dex_bytes(dex_bytes), self.ctx.getDir("dex_opt", 0).getAbsolutePath(), None, parent_loader)

    def _deploy_dex_bytes(self, dex_bytes: bytes) -> str:
        dex_dir = self.ctx.getDir("dex_plugins", 0).getAbsolutePath()
        dest_path = os.path.join(dex_dir, f"extera_weather_{hashlib.md5(dex_bytes).hexdigest()[:12]}.dex")
        if not os.path.exists(dest_path) or os.path.getsize(dest_path) != len(dex_bytes):
            for fname in os.listdir(dex_dir):
                if fname.startswith("extera_weather_") and fname.endswith(".dex"):
                    try:
                        old_path = os.path.join(dex_dir, fname)
                        File(old_path).setWritable(True)
                        os.remove(old_path)
                    except Exception:
                        pass
            with open(dest_path, "wb") as f:
                f.write(dex_bytes)
        try:
            os.chmod(dest_path, 0o444)
            File(dest_path).setReadOnly()
        except Exception:
            pass
        return dest_path
