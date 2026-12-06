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
LOG_TAG = "[exteraWeather]"
SCENES = ("clear_day", "clear_night", "cloudy", "overcast", "fog", "drizzle", "rain", "snow", "thunder")
MEDIA_FILES = tuple((f"video/weather_{k}{ext}", f"weather_{k}{ext}") for k in SCENES for ext in ("_loop.mp4", "_poster.jpg"))


def _app_log_lines(msg: str, level: str = "INFO") -> None:
    """Emit each non-empty line separately to exteraGram android_utils.log so newlines are never truncated."""
    prefix = f"{LOG_TAG} " if level == "INFO" else f"{LOG_TAG} [{level}] "
    for raw_line in str(msg).splitlines():
        line = raw_line.rstrip()
        if line:
            try:
                app_log(f"{prefix}{line}")
            except Exception:
                pass


def _unwrap_java_throwable(exc: Any):
    """Unwrap Java InvocationTargetException / nested getCause() chains and return (root, full_stack_str)."""
    chain = []
    cur = exc
    seen = set()
    for _ in range(10):
        if cur is None or id(cur) in seen:
            break
        seen.add(id(cur))
        chain.append(cur)
        nxt = None
        for attr in ("getTargetException", "getCause"):
            getter = getattr(cur, attr, None)
            if callable(getter):
                try:
                    cand = getter()
                    if cand is not None and cand is not cur:
                        nxt = cand
                        break
                except Exception:
                    pass
        if nxt is None:
            nxt = getattr(cur, "__cause__", None) or getattr(cur, "__context__", None)
        cur = nxt

    root = chain[-1] if chain else exc
    java_stack = ""
    try:
        jlog = jclass("android.util.Log")
        for item in reversed(chain):
            try:
                st = str(jlog.getStackTraceString(item) or "").strip()
                if st:
                    java_stack = st
                    break
            except Exception:
                continue
    except Exception:
        pass
    return root, java_stack


def _fmt_err(e: Exception) -> str:
    root, _ = _unwrap_java_throwable(e)
    base = f"{type(e).__name__}: {e}"
    if root is not None and root is not e:
        return f"{base} | root={type(root).__name__}: {root}"
    return base


def _log_exception(stage: str, exc: Exception, logger=None) -> None:
    root, java_stack = _unwrap_java_throwable(exc)
    summary = f"{stage}: {_fmt_err(exc)}"
    _app_log_lines(summary, level="ERROR")
    if java_stack:
        _app_log_lines("Java stacktrace:\n" + java_stack, level="ERROR")
    py_tb = traceback.format_exc()
    if py_tb and py_tb.strip() != "NoneType: None":
        _app_log_lines("Python traceback:\n" + py_tb, level="ERROR")
    if logger is not None:
        try:
            full = summary + (f"\n{java_stack}" if java_stack else "") + (f"\n{py_tb}" if py_tb else "")
            logger.error(full)
        except Exception:
            pass


def _cleanup_previous_bridge(logger=None):
    prev = getattr(builtins, GLOBAL_STATE_KEY, None)
    if prev is None:
        return
    try:
        inst, method = prev if isinstance(prev, tuple) and len(prev) == 2 else (None, prev)
        if method is not None:
            method.invoke(inst, jarray(JObject)([]))
            _app_log_lines("Previous bridge unloaded cleanly", level="DEBUG")
    except Exception as e:
        _app_log_lines(f"Previous bridge cleanup notice: {_fmt_err(e)}", level="WARN")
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
        self._m_debug_summary = None
        self._load_gen = 0

    def on_plugin_load(self):
        try:
            from org.telegram.messenger import ApplicationLoader

            self.ctx = ApplicationLoader.applicationContext
            if not self.ctx:
                _app_log_lines("ApplicationContext is null, aborting load", level="ERROR")
                self.logger.error("ApplicationContext is null, aborting")
                return

            self._load_gen += 1
            gen = self._load_gen

            dex_bytes = self._read_asset_bytes("dex/classes.dex")
            dex_md5 = hashlib.md5(dex_bytes).hexdigest()[:10]
            _app_log_lines(f"on_plugin_load gen={gen} dex={len(dex_bytes)}B md5={dex_md5}", level="DEBUG")

            loader = self._create_dex_loader(dex_bytes, self.ctx.getClassLoader())
            _app_log_lines(f"DexLoader={type(loader).__name__}", level="DEBUG")

            bridge_cls = loader.loadClass(BRIDGE_CLASS)
            obj_cls, str_cls = JClass.forName("java.lang.Object"), JClass.forName("java.lang.String")

            m_on_load = bridge_cls.getMethod("onLoad", jarray(JClass)([obj_cls, str_cls, str_cls]))
            m_on_unload = bridge_cls.getMethod("onUnload", jarray(JClass)([]))
            m_open_weather = bridge_cls.getMethod("openWeatherFromPython", jarray(JClass)([]))
            try:
                m_debug_summary = bridge_cls.getMethod("getDebugSummary", jarray(JClass)([]))
            except Exception:
                m_debug_summary = None

            media_dir = self._deploy_media_assets()
            drawer_title = str(strings("drawer_title") or "Погода")
            ctx_ref = self.ctx
            _app_log_lines(f"Bridge resolved, scheduling UI attach (title='{drawer_title}', media='{media_dir}')", level="DEBUG")

            def _attach():
                if self._load_gen != gen:
                    _app_log_lines(f"Skipping stale UI attach gen={gen} (current={self._load_gen})", level="DEBUG")
                    return
                try:
                    self._unload_sync()
                    _cleanup_previous_bridge(self.logger)
                    self._dex_loader, self._bridge_cls = loader, bridge_cls
                    self._m_on_unload, self._m_open_weather = m_on_unload, m_open_weather
                    self._m_debug_summary = m_debug_summary
                    m_on_load.invoke(None, jarray(JObject)([ctx_ref, media_dir, drawer_title]))
                    setattr(builtins, GLOBAL_STATE_KEY, (None, m_on_unload))
                    summary = ""
                    if m_debug_summary is not None:
                        try:
                            summary = " | " + str(m_debug_summary.invoke(None, jarray(JObject)([])))
                        except Exception:
                            pass
                    _app_log_lines(f"loaded OK{summary}")
                except Exception as exc:
                    _log_exception("UI attach error", exc, self.logger)

            run_on_ui_thread(_attach)
            self.logger.info(strings("loaded"))
        except Exception as exc:
            _log_exception("Failed to load plugin", exc, self.logger)
            raise

    def on_plugin_unload(self):
        self._load_gen += 1
        _app_log_lines(f"on_plugin_unload gen={self._load_gen}", level="DEBUG")
        run_on_ui_thread(lambda: (self._unload_sync(), _cleanup_previous_bridge(self.logger)))
        self.ctx = None
        self.logger.info(strings("unloaded"))

    def _unload_sync(self):
        if self._m_on_unload is not None:
            try:
                self._m_on_unload.invoke(None, jarray(JObject)([]))
            except Exception as e:
                _log_exception("Unload error", e, self.logger)
        self._bridge_cls = self._dex_loader = self._m_on_unload = self._m_open_weather = self._m_debug_summary = None

    def _open_weather_clicked(self, _view=None):
        if self._m_open_weather is None:
            _app_log_lines("openWeather ignored: bridge not loaded", level="WARN")
            return

        def _launch():
            try:
                _app_log_lines("Opening Weather screen...", level="DEBUG")
                self._m_open_weather.invoke(None, jarray(JObject)([]))
            except Exception as e:
                _log_exception("openWeather error", e, self.logger)

        run_on_ui_thread(_launch)

    def _open_nav_settings_clicked(self, _view=None):
        def _launch():
            try:
                frag = jclass("org.telegram.ui.LaunchActivity").getSafeLastFragment()
                if frag is not None:
                    frag.presentFragment(jclass("com.exteragram.messenger.preferences.appearance.AppNavigationPreferencesActivity")())
            except Exception as e:
                _log_exception("openNavSettings error", e, self.logger)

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
        marker = os.path.join(out_dir, ".media_v4_h264_loop.ok")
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
                _app_log_lines(f"media deploy warning for {rel_path}: {_fmt_err(e)}", level="WARN")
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
            _app_log_lines(f"InMemoryDexClassLoader fallback -> DexClassLoader: {_fmt_err(e)}", level="WARN")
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
