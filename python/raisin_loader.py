from java import jarray, jbyte
from java.lang import Class, Object
from java.nio import ByteBuffer
from dalvik.system import InMemoryDexClassLoader


class RaisinDexRuntime:
    def __init__(self, dex_bytes: bytes, parent_class_loader):
        self.loader = InMemoryDexClassLoader(
            ByteBuffer.wrap(jarray(jbyte)(dex_bytes)),
            parent_class_loader,
        )
        self._class_cache = {}

    @classmethod
    def from_file(cls, dex_path: str, android_context):
        with open(dex_path, "rb") as f:
            dex_bytes = f.read()
        return cls(dex_bytes, android_context.getClassLoader())

    def load_class(self, fqcn: str):
        cached = self._class_cache.get(fqcn)
        if cached is not None:
            return cached
        loaded = Class.forName(fqcn, True, self.loader)
        self._class_cache[fqcn] = loaded
        return loaded

    def call_static(self, fqcn: str, method_name: str, param_classes=None, args=None):
        cls = self.load_class(fqcn)
        p_types = jarray(Class)(param_classes or [])
        a_vals = jarray(Object)(args or [])
        method = cls.getMethod(method_name, p_types)
        return method.invoke(None, a_vals)

    def dispose(self):
        try:
            self.call_static("org.grapesnt.raisin.RaisinCallbacks", "clearAll")
        except Exception:
            pass
        self._class_cache.clear()
        self.loader = None
