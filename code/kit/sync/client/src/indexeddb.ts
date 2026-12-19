import type { SyncEntry, Transaction } from "./protocol";
import type { LocalStore, Row, StoredState } from "./store";

/** Bump when the stored shape changes; older local copies are then discarded and downloaded again. */
const VERSION = 1;

type Stored = { model: string; id: string; data: Row };
type Queued = { seq?: number; transaction: Transaction };

/** A request's result, once it has one. */
function done<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

/** When a transaction has written everything, or why it didn't. */
function finished(tx: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error);
    tx.onabort = () =>
      reject(tx.error ?? new DOMException("The transaction was aborted.", "AbortError"));
  });
}

/** Keeps the local copy of a workspace in IndexedDB. */
export class IndexedDbStore implements LocalStore {
  #db?: Promise<IDBDatabase>;
  readonly #name: string;

  constructor(name: string) {
    this.#name = name;
  }

  async #open(): Promise<IDBDatabase> {
    if (this.#db) return this.#db;
    const opening = new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open(this.#name, VERSION);
      request.onupgradeneeded = () => {
        const db = request.result;
        // oxlint-disable-next-line unicorn/no-useless-spread -- a copy: the list shrinks as stores go
        for (const store of [...db.objectStoreNames]) db.deleteObjectStore(store);
        db.createObjectStore("records", { keyPath: ["model", "id"] });
        db.createObjectStore("meta");
        db.createObjectStore("outbox", { keyPath: "seq", autoIncrement: true }).createIndex(
          "by_transaction",
          "transaction.id",
        );
      };
      request.onsuccess = () => {
        const db = request.result;
        // Another tab wants to delete or upgrade the database: let it.
        db.onversionchange = () => this.close();
        resolve(db);
      };
      request.onerror = () => reject(request.error);
    });
    this.#db = opening;
    try {
      return await opening;
    } catch (error) {
      if (this.#db === opening) this.#db = undefined;
      throw error;
    }
  }

  close(): void {
    void this.#db?.then((db) => db.close()).catch(() => {});
    this.#db = undefined;
  }

  async load(): Promise<StoredState> {
    const db = await this.#open();
    const tx = db.transaction(["records", "meta", "outbox"]);
    const [rows, epoch, syncId, outbox] = await Promise.all([
      done(tx.objectStore("records").getAll()) as Promise<Stored[]>,
      done(tx.objectStore("meta").get("epoch")) as Promise<unknown>,
      done(tx.objectStore("meta").get("syncId")) as Promise<unknown>,
      done(tx.objectStore("outbox").getAll()) as Promise<Queued[]>,
    ]);

    const records = new Map<string, Map<string, Row>>();
    for (const { model, id, data } of rows) {
      let byId = records.get(model);
      if (!byId) {
        byId = new Map();
        records.set(model, byId);
      }
      byId.set(id, data);
    }
    return {
      epoch: typeof epoch === "string" ? epoch : null,
      syncId: typeof syncId === "number" ? syncId : 0,
      records,
      outbox: outbox.map((item) => item.transaction),
    };
  }

  async reset(epoch: string, syncId: number, records: Map<string, Map<string, Row>>) {
    const db = await this.#open();
    const tx = db.transaction(["records", "meta"], "readwrite");
    const written = finished(tx);
    const store = tx.objectStore("records");
    store.clear();
    for (const [model, rows] of records) {
      for (const [id, data] of rows) void store.put({ model, id, data });
    }
    void tx.objectStore("meta").put(epoch, "epoch");
    void tx.objectStore("meta").put(syncId, "syncId");
    await written;
  }

  async apply(entries: SyncEntry[], syncId: number) {
    const db = await this.#open();
    const tx = db.transaction(["records", "meta"], "readwrite");
    const written = finished(tx);
    const store = tx.objectStore("records");
    for (const entry of entries) {
      if (entry.data) {
        void store.put({ model: entry.model, id: entry.model_id, data: entry.data as Row });
      } else {
        void store.delete([entry.model, entry.model_id]);
      }
    }
    void tx.objectStore("meta").put(syncId, "syncId");
    await written;
  }

  async addToOutbox(transaction: Transaction) {
    const db = await this.#open();
    const tx = db.transaction("outbox", "readwrite");
    const written = finished(tx);
    tx.objectStore("outbox").add({ transaction } satisfies Queued);
    await written;
  }

  async removeFromOutbox(transactionId: string) {
    const db = await this.#open();
    const tx = db.transaction("outbox", "readwrite");
    const written = finished(tx);
    const store = tx.objectStore("outbox");
    const key = await done(store.index("by_transaction").getKey(transactionId));
    if (key !== undefined) store.delete(key);
    await written;
  }
}
