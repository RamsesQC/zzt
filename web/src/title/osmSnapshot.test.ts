import type { Feature, Polygon } from "geojson";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ProjectID } from "../common/ProjectStorage";
import {
  fetchOsmXml,
  loadOrFetchOsmSnapshot,
  OsmSnapshotStorage,
  OsmSnapshotStorageError,
  type OsmSnapshotMetadata,
} from "./osmSnapshot";

const boundary: Feature<Polygon> = {
  type: "Feature",
  properties: {},
  geometry: {
    type: "Polygon",
    coordinates: [
      [
        [-1, 50],
        [-1, 51],
        [0, 51],
        [0, 50],
        [-1, 50],
      ],
    ],
  },
};

const projectID = "test-project" as ProjectID;
const osmXml = '<?xml version="1.0"?><osm version="0.6"></osm>';
const metadata: OsmSnapshotMetadata = {
  fetchedAt: "2026-12-05T00:00:00.000Z",
  endpoint: "https://overpass-api.de/api/interpreter",
  boundary: JSON.stringify(boundary.geometry),
};

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Overpass request handling", () => {
  it("retries a rate-limited response and returns valid OSM XML", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response("busy", {
          status: 429,
          headers: { "Retry-After": "0" },
        }),
      )
      .mockResolvedValueOnce(new Response(osmXml, { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    await expect(fetchOsmXml(boundary)).resolves.toMatchObject({
      xml: osmXml,
      metadata: {
        endpoint: "https://overpass.private.coffee/api/interpreter",
        boundary: metadata.boundary,
      },
    });
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(new URL(fetchMock.mock.calls[0][0]).hostname).toBe(
      "overpass-api.de",
    );
    expect(new URL(fetchMock.mock.calls[1][0]).hostname).toBe(
      "overpass.private.coffee",
    );
    expect(fetchMock.mock.calls[1][1]).toMatchObject({
      method: "POST",
      headers: {
        "Content-Type": "application/x-www-form-urlencoded",
      },
    });
  });

  it("limits retries for transient server errors", async () => {
    const fetchMock = vi.fn().mockImplementation(
      () =>
        new Response("busy", {
          status: 503,
          headers: { "Retry-After": "0" },
        }),
    );
    vi.stubGlobal("fetch", fetchMock);
    const statuses: string[] = [];

    await expect(
      fetchOsmXml(boundary, { onStatus: (message) => statuses.push(message) }),
    ).rejects.toMatchObject({
      kind: "http",
      status: 503,
      message: expect.stringContaining(
        "Previous attempts: Attempt 1 (overpass-api.de): HTTP 503; Attempt 2 (overpass.private.coffee): HTTP 503; Attempt 3 (overpass.private.coffee): HTTP 503.",
      ),
    });

    expect(fetchMock).toHaveBeenCalledTimes(4);
    expect(statuses).toEqual([
      "Contacting overpass-api.de (attempt 1 of 4)…",
      "Contacting overpass.private.coffee (attempt 2 of 4)…",
      "Contacting overpass.private.coffee (attempt 3 of 4)…",
      "Contacting overpass.private.coffee (attempt 4 of 4)…",
    ]);
  });

  it("reports non-retryable HTTP errors without repeating the request", async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValue(new Response("bad query", { status: 400 }));
    vi.stubGlobal("fetch", fetchMock);

    await expect(fetchOsmXml(boundary)).rejects.toMatchObject({
      message: "Overpass responded with HTTP 400.",
      kind: "http",
      status: 400,
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("rejects a successful response that is not OSM XML", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.fn().mockImplementation(
      () =>
        new Response(
          "<!doctype html><html><head><title>Proxy failure</title></head><body>Error</body></html>",
          {
            status: 200,
            headers: { "Content-Type": "text/html" },
          },
        ),
    );
    vi.stubGlobal("fetch", fetchMock);
    const request = fetchOsmXml(boundary);
    const assertion = expect(request).rejects.toMatchObject({
      kind: "invalid-response",
      message: expect.stringContaining(
        'Overpass returned an HTML page (HTTP 200, text/html, page title "Proxy failure", response excerpt "Error"). Endpoint: overpass.private.coffee.',
      ),
    });
    await vi.runAllTimersAsync();
    await assertion;
    expect(fetchMock).toHaveBeenCalledTimes(4);
  });
});

describe("custom project OSM snapshots", () => {
  it("uses a cached snapshot without contacting Overpass", async () => {
    const bytes = new TextEncoder().encode(osmXml);
    const storage = {
      get: vi.fn().mockResolvedValue({ bytes, metadata }),
      put: vi.fn(),
    };
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);

    await expect(
      loadOrFetchOsmSnapshot(projectID, boundary, { storage }),
    ).resolves.toEqual({ bytes });
    expect(fetchMock).not.toHaveBeenCalled();
    expect(storage.put).not.toHaveBeenCalled();
  });

  it("does not replace a corrupt cache entry silently", async () => {
    const storage = {
      get: vi.fn().mockResolvedValue({
        bytes: new TextEncoder().encode("<html>error</html>"),
        metadata,
      }),
      put: vi.fn(),
    };
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);

    await expect(
      loadOrFetchOsmSnapshot(projectID, boundary, { storage }),
    ).rejects.toMatchObject({ kind: "corrupt" });
    expect(fetchMock).not.toHaveBeenCalled();
    expect(storage.put).not.toHaveBeenCalled();
  });

  it("reports snapshot storage failures when the Overpass fallback also fails", async () => {
    const storage = {
      get: vi
        .fn()
        .mockRejectedValue(
          new OsmSnapshotStorageError(
            "IndexedDB is unavailable.",
            "unavailable",
          ),
        ),
      put: vi.fn(),
    };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockImplementation(
        () =>
          new Response("busy", {
            status: 502,
            headers: { "Retry-After": "0" },
          }),
      ),
    );

    await expect(
      loadOrFetchOsmSnapshot(projectID, boundary, { storage }),
    ).rejects.toMatchObject({
      kind: "http",
      status: 502,
      message: expect.stringContaining("IndexedDB is unavailable."),
    });
  });

  it("fetches and stores OSM for a legacy project without a cache entry", async () => {
    const storage = {
      get: vi.fn().mockResolvedValue(undefined),
      put: vi.fn().mockResolvedValue(undefined),
    };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(new Response(osmXml, { status: 200 })),
    );

    const result = await loadOrFetchOsmSnapshot(projectID, boundary, {
      storage,
    });

    expect(new TextDecoder().decode(result.bytes)).toBe(osmXml);
    const [savedProjectID, savedBytes, savedMetadata] =
      storage.put.mock.calls[0];
    expect(savedProjectID).toBe(projectID);
    expect(new TextDecoder().decode(savedBytes)).toBe(osmXml);
    expect(savedMetadata).toMatchObject({
      endpoint: metadata.endpoint,
      boundary: metadata.boundary,
    });
    expect(result.cacheWarning).toBeUndefined();
  });

  it("returns usable OSM and a retryable snapshot if cache storage fails", async () => {
    const storage = {
      get: vi.fn().mockResolvedValue(undefined),
      put: vi.fn().mockRejectedValue(new Error("quota unavailable")),
    };
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(new Response(osmXml, { status: 200 })),
    );

    const result = await loadOrFetchOsmSnapshot(projectID, boundary, {
      storage,
    });

    expect(new TextDecoder().decode(result.bytes)).toBe(osmXml);
    expect(result.cacheWarning).toContain("quota unavailable");
    expect(result.uncachedSnapshot?.metadata.endpoint).toBe(metadata.endpoint);
  });

  it("round-trips snapshot bytes through IndexedDB", async () => {
    const storage = new OsmSnapshotStorage(makeFakeIndexedDB());
    const bytes = new TextEncoder().encode(osmXml);

    await storage.put(projectID, bytes, metadata);

    const snapshot = await storage.get(projectID);
    expect(snapshot?.metadata).toEqual(metadata);
    expect(new TextDecoder().decode(snapshot!.bytes)).toBe(osmXml);
  });

  it("deletes a project's snapshot from IndexedDB", async () => {
    const storage = new OsmSnapshotStorage(makeFakeIndexedDB());
    const bytes = new TextEncoder().encode(osmXml);
    await storage.put(projectID, bytes, metadata);

    await storage.delete(projectID);

    await expect(storage.get(projectID)).resolves.toBeUndefined();
  });
});

function makeFakeIndexedDB(): Pick<IDBFactory, "open"> {
  const records = new Map<string, unknown>();
  let database: IDBDatabase | undefined;

  const open = vi.fn((_name: string, _version?: number) => {
    const request: {
      result: IDBDatabase;
      onupgradeneeded: IDBOpenDBRequest["onupgradeneeded"];
      onsuccess: IDBOpenDBRequest["onsuccess"];
    } = {
      result: undefined as unknown as IDBDatabase,
      onupgradeneeded: null,
      onsuccess: null,
    };
    queueMicrotask(() => {
      if (!database) {
        database = makeFakeDatabase(records);
        request.result = database;
        request.onupgradeneeded?.call(
          request as unknown as IDBOpenDBRequest,
          new Event("upgradeneeded") as IDBVersionChangeEvent,
        );
      }
      request.result = database;
      request.onsuccess?.call(
        request as unknown as IDBOpenDBRequest,
        new Event("success"),
      );
    });
    return request as unknown as IDBOpenDBRequest;
  });

  return { open } as Pick<IDBFactory, "open">;
}

function makeFakeDatabase(records: Map<string, unknown>): IDBDatabase {
  const stores = new Set<string>();
  const objectStoreNames = {
    contains: (name: string) => stores.has(name),
  } as DOMStringList;

  const database = {
    objectStoreNames,
    createObjectStore: (name: string) => {
      stores.add(name);
      return {} as IDBObjectStore;
    },
    transaction: () => {
      const transaction: {
        error: DOMException | null;
        oncomplete: IDBTransaction["oncomplete"];
        onerror: IDBTransaction["onerror"];
        onabort: IDBTransaction["onabort"];
        objectStore: () => {
          get: (key: string) => IDBRequest<unknown>;
          put: (value: { projectID: string }) => number;
          delete: (key: string) => number;
        };
      } = {
        error: null,
        oncomplete: null,
        onerror: null,
        onabort: null,
        objectStore: () => ({
          get: (key: string) => {
            const request: {
              result: unknown;
              onsuccess: IDBRequest<unknown>["onsuccess"];
            } = { result: undefined, onsuccess: null };
            queueMicrotask(() => {
              request.result = records.get(key);
              request.onsuccess?.call(
                request as unknown as IDBRequest<unknown>,
                new Event("success"),
              );
            });
            return request as unknown as IDBRequest<unknown>;
          },
          put: (value: { projectID: string }) => {
            records.set(value.projectID, value);
            queueMicrotask(() => {
              transaction.oncomplete?.call(
                transaction as unknown as IDBTransaction,
                new Event("complete"),
              );
            });
            return 0;
          },
          delete: (key: string) => {
            records.delete(key);
            queueMicrotask(() => {
              transaction.oncomplete?.call(
                transaction as unknown as IDBTransaction,
                new Event("complete"),
              );
            });
            return 0;
          },
        }),
      };
      return transaction as unknown as IDBTransaction;
    },
  };
  return database as unknown as IDBDatabase;
}
