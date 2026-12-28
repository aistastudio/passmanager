// The extension has no native keychain API. A non-exportable Web Crypto key
// protects the pairing token in the extension's own IndexedDB. This is profile
// storage, not a protection against software controlling the entire profile.
function access(mode, operation) {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open("passmanager-pairing", 1);
    open.onerror = () => reject(open.error);
    open.onupgradeneeded = () => open.result.createObjectStore("connection");
    open.onsuccess = () => {
      const db = open.result;
      try {
        const tx = db.transaction("connection", mode);
        const request = operation(tx.objectStore("connection"));
        tx.oncomplete = () => resolve(request.result);
        tx.onabort = () => reject(tx.error);
      } catch (error) {
        reject(error);
      } finally {
        db.close();
      }
    };
  });
}

export async function savePairing(token) {
  if (!globalThis.indexedDB) {
    if (token) throw new Error("No profile key storage");
    return;
  }
  if (!token) return access("readwrite", store => store.clear());
  const key = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const body = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, new TextEncoder().encode(token));
  await access("readwrite", store => store.put({ key, iv, body }, "browser"));
}

export async function readPairing() {
  if (!globalThis.indexedDB) return;
  const record = await access("readonly", store => store.get("browser"));
  if (!record) return;
  const bytes = await crypto.subtle.decrypt({ name: "AES-GCM", iv: record.iv }, record.key, record.body);
  return new TextDecoder().decode(bytes);
}
