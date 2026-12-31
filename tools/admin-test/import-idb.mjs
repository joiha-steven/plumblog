// A small IndexedDB for the import tests: values are cloned, a transaction lands whole or not at
// all, and opening can be refused, blocked or find another version. Real browsers are not covered.
const later = (f) => setTimeout(f, 0);
const oops = (name) => Object.assign(new Error(name), { name });

export function fakeIdb() {
  /** name -> { version, stores: Map(name -> Map(key -> value)) } */
  const dbs = new Map();
  const idb = {
    dbs,
    /** `(op, key, value, store) => error name | undefined`: refuses a write. */
    refuse: null,
    /** What `open` does instead: an error name, `blocked`, or `throw`. */
    broken: null,
    /** Transactions that landed, writes only. */
    landed: 0,
    /** Transactions asked for that write. */
    begun: 0,
    /** The tab dies at the n-th save, `before` or `after` it lands; `died` is told. */
    dieAt: null,
    died: null,
    open(name, version) {
      if (idb.broken === "throw") throw oops("SecurityError");
      const req = {};
      later(() => {
        if (idb.broken === "blocked") return req.onblocked?.();
        if (idb.broken) return (req.error = oops(idb.broken)), req.onerror?.({ preventDefault() {} });
        let at = dbs.get(name);
        if (at && at.version > version) return (req.error = oops("VersionError")), req.onerror?.({ preventDefault() {} });
        const old = at?.version ?? 0;
        if (!at) dbs.set(name, (at = { version, stores: new Map() }));
        at.version = version;
        req.result = connection(at);
        if (old < version) req.onupgradeneeded?.({ oldVersion: old });
        req.onsuccess?.();
      });
      return req;
    },
  };
  const connection = (at) => ({
    close() {},
    objectStoreNames: { contains: (s) => at.stores.has(s), [Symbol.iterator]: () => at.stores.keys() },
    createObjectStore: (s) => void at.stores.set(s, new Map()),
    deleteObjectStore: (s) => void at.stores.delete(s),
    transaction(_names, mode) {
      const work = new Map(Array.from(at.stores, ([k, v]) => [k, new Map(v)]));
      const tx = { error: null, abort: () => ((dead = true), later(() => tx.onabort?.())) };
      let open = 0;
      let dead = false;
      let wrote = false;
      const settle = () => {
        if (open || dead) return;
        dead = true;
        if (mode === "readwrite") for (const [k, v] of work) at.stores.set(k, v);
        if (wrote) idb.landed++;
        if (wrote && idb.dieAt?.after === idb.landed) return idb.died();
        tx.oncomplete?.();
      };
      if (mode === "readwrite" && ++idb.begun === idb.dieAt?.before) {
        dead = true;
        idb.died();
      }
      const ask = (act) => {
        const req = {};
        open++;
        later(() => {
          open--;
          if (dead) return;
          const why = act(req);
          if (why) {
            dead = true;
            tx.error = req.error = oops(why);
            req.onerror?.({ preventDefault() {} });
            return tx.onabort?.();
          }
          req.onsuccess?.();
          later(settle);
        });
        return req;
      };
      const write = (op, s, key, value, act) => ask(() => idb.refuse?.(op, key, value, s) ?? ((wrote = true), act(), undefined));
      tx.objectStore = (s) => ({
        get: (key) => ask((r) => void (r.result = structuredClone(work.get(s).get(key)))),
        getAll: () => ask((r) => void (r.result = Array.from(work.get(s).entries()).sort((a, b) => (a[0] < b[0] ? -1 : 1)).map(([, v]) => structuredClone(v)))),
        put: (value, key) => write("put", s, key, value, () => work.get(s).set(key, structuredClone(value))),
        delete: (key) => write("delete", s, key, undefined, () => work.get(s).delete(key)),
        clear: () => write("clear", s, undefined, undefined, () => work.get(s).clear()),
      });
      later(() => later(settle));
      return tx;
    },
  });
  return idb;
}

/** `navigator.locks`, for one name: `steal()` takes it away as another tab could. */
export function fakeLocks() {
  let held = null;
  return {
    get held() {
      return held !== null;
    },
    steal() {
      held?.lose(oops("AbortError"));
      held = null;
    },
    /** What the browser does when the tab that holds it goes away. */
    drop() {
      held = null;
    },
    request(_name, opts, use) {
      if (held && opts.ifAvailable) return Promise.resolve(use(null));
      return new Promise((done, lose) => {
        const mine = { lose };
        held = mine;
        Promise.resolve(use({ name: _name })).then((v) => {
          if (held === mine) held = null;
          done(v);
        }, lose);
      });
    },
  };
}
