import type { Feature, MultiPolygon, Polygon } from "geojson";
import { overpassQueryForPolygon } from "svelte-utils/overpass";
import type { ProjectID } from "../common/ProjectStorage";

const DATABASE_NAME = "ltn-osm-snapshots";
const DATABASE_VERSION = 1;
const STORE_NAME = "snapshots";
const MAX_ATTEMPTS = 4;
const REQUEST_TIMEOUT_MS = 30_000;
const MAX_RETRY_DELAY_MS = 10_000;
const FALLBACK_OVERPASS_HOST = "overpass.private.coffee";

export type OverpassStatus = (message: string) => void;

export interface OsmSnapshotMetadata {
  fetchedAt: string;
  endpoint: string;
  boundary: string;
}

export interface OsmSnapshot {
  bytes: Uint8Array<ArrayBufferLike>;
  metadata: OsmSnapshotMetadata;
}

interface StoredOsmSnapshot {
  projectID: ProjectID;
  format: "osm-xml";
  version: 1;
  fetchedAt: string;
  endpoint: string;
  boundary: string;
  byteLength: number;
  data: ArrayBuffer;
}

export class OsmSnapshotStorageError extends Error {
  constructor(
    message: string,
    readonly kind: "unavailable" | "corrupt",
  ) {
    super(message);
    this.name = "OsmSnapshotStorageError";
  }
}

export class OverpassRequestError extends Error {
  constructor(
    message: string,
    readonly kind:
      | "http"
      | "network"
      | "timeout"
      | "cancelled"
      | "invalid-response",
    readonly status?: number,
  ) {
    super(message);
    this.name = "OverpassRequestError";
  }
}

export class OsmSnapshotStorage {
  private database?: Promise<IDBDatabase>;

  constructor(private readonly factory?: Pick<IDBFactory, "open">) {}

  async get(projectID: ProjectID): Promise<OsmSnapshot | undefined> {
    const database = await this.openDatabase();
    const transaction = database.transaction(STORE_NAME, "readonly");
    const request = transaction.objectStore(STORE_NAME).get(projectID);
    const stored = await requestResult<StoredOsmSnapshot | undefined>(request);

    if (stored === undefined) {
      return undefined;
    }

    if (
      stored.projectID !== projectID ||
      stored.format !== "osm-xml" ||
      stored.version !== 1 ||
      typeof stored.fetchedAt !== "string" ||
      typeof stored.endpoint !== "string" ||
      typeof stored.boundary !== "string" ||
      !(stored.data instanceof ArrayBuffer) ||
      stored.data.byteLength === 0 ||
      stored.data.byteLength !== stored.byteLength
    ) {
      throw new OsmSnapshotStorageError(
        "The saved OSM snapshot is incomplete or has an unsupported format.",
        "corrupt",
      );
    }

    return {
      bytes: new Uint8Array(stored.data),
      metadata: {
        fetchedAt: stored.fetchedAt,
        endpoint: stored.endpoint,
        boundary: stored.boundary,
      },
    };
  }

  async put(
    projectID: ProjectID,
    bytes: Uint8Array<ArrayBufferLike>,
    metadata: OsmSnapshotMetadata,
  ): Promise<void> {
    if (bytes.byteLength === 0) {
      throw new OsmSnapshotStorageError(
        "Refusing to store an empty OSM snapshot.",
        "corrupt",
      );
    }

    const database = await this.openDatabase();
    const transaction = database.transaction(STORE_NAME, "readwrite");
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    transaction.objectStore(STORE_NAME).put({
      projectID,
      format: "osm-xml",
      version: 1,
      fetchedAt: metadata.fetchedAt,
      endpoint: metadata.endpoint,
      boundary: metadata.boundary,
      byteLength: copy.byteLength,
      data: copy.buffer,
    } satisfies StoredOsmSnapshot);

    await transactionResult(transaction);
  }

  async delete(projectID: ProjectID): Promise<void> {
    const database = await this.openDatabase();
    const transaction = database.transaction(STORE_NAME, "readwrite");
    transaction.objectStore(STORE_NAME).delete(projectID);
    await transactionResult(transaction);
  }

  private openDatabase(): Promise<IDBDatabase> {
    if (this.database) {
      return this.database;
    }

    const database = new Promise<IDBDatabase>((resolve, reject) => {
      const indexedDBFactory =
        this.factory ??
        (typeof indexedDB == "undefined" ? undefined : indexedDB);
      if (!indexedDBFactory) {
        reject(
          new OsmSnapshotStorageError(
            "This browser does not support local OSM snapshot storage.",
            "unavailable",
          ),
        );
        return;
      }

      const request = indexedDBFactory.open(DATABASE_NAME, DATABASE_VERSION);
      request.onupgradeneeded = () => {
        const database = request.result;
        if (!database.objectStoreNames.contains(STORE_NAME)) {
          database.createObjectStore(STORE_NAME, { keyPath: "projectID" });
        }
      };
      request.onsuccess = () => resolve(request.result);
      request.onerror = () =>
        reject(
          new OsmSnapshotStorageError(
            `Could not open local OSM snapshot storage: ${request.error?.message ?? "unknown IndexedDB error"}`,
            "unavailable",
          ),
        );
      request.onblocked = () =>
        reject(
          new OsmSnapshotStorageError(
            "Local OSM snapshot storage is blocked by another open app tab.",
            "unavailable",
          ),
        );
    }).catch((error: unknown) => {
      this.database = undefined;
      if (error instanceof OsmSnapshotStorageError) {
        throw error;
      }
      throw new OsmSnapshotStorageError(
        `Could not access local OSM snapshot storage: ${errorMessage(error)}`,
        "unavailable",
      );
    });

    this.database = database;
    return database;
  }
}

export const osmSnapshotStorage = new OsmSnapshotStorage();

export async function fetchOsmXml(
  boundary: Feature<Polygon | MultiPolygon>,
  options: {
    onStatus?: OverpassStatus;
    signal?: AbortSignal;
  } = {},
): Promise<{ xml: string; metadata: OsmSnapshotMetadata }> {
  const primaryUrl = new URL(overpassQueryForPolygon(boundary));
  const query = primaryUrl.searchParams.get("data");
  if (query === null) {
    throw new Error("The generated Overpass request is missing its query.");
  }
  const fallbackUrl = new URL(primaryUrl);
  fallbackUrl.hostname = FALLBACK_OVERPASS_HOST;
  fallbackUrl.search = "";
  const endpoints: Array<{
    url: string;
    endpointUrl: URL;
    init?: RequestInit;
  }> = [
    { url: primaryUrl.href, endpointUrl: primaryUrl },
    {
      url: `${fallbackUrl.origin}${fallbackUrl.pathname}`,
      endpointUrl: fallbackUrl,
      init: {
        method: "POST",
        headers: {
          "Content-Type": "application/x-www-form-urlencoded",
        },
        body: new URLSearchParams({ data: query }).toString(),
      },
    },
  ];
  const previousFailures: string[] = [];

  for (let attempt = 1; attempt <= MAX_ATTEMPTS; attempt++) {
    if (options.signal?.aborted) {
      throw new OverpassRequestError(
        "The Overpass request was cancelled.",
        "cancelled",
      );
    }
    const target = endpoints[Math.min(attempt - 1, endpoints.length - 1)];
    const endpointUrl = target.endpointUrl;
    const endpoint = `${endpointUrl.origin}${endpointUrl.pathname}`;
    options.onStatus?.(
      `Contacting ${endpointUrl.hostname} (attempt ${attempt} of ${MAX_ATTEMPTS})…`,
    );

    try {
      const { response, xml } = await fetchWithTimeout(
        target.url,
        options.signal,
        target.init,
      );
      if (!response.ok) {
        const error = new OverpassRequestError(
          `Overpass responded with HTTP ${response.status}.`,
          "http",
          response.status,
        );
        if (!isRetryable(error) || attempt == MAX_ATTEMPTS) {
          throw error;
        }
        previousFailures.push(
          `Attempt ${attempt} (${endpointUrl.hostname}): HTTP ${response.status}`,
        );
        await waitBeforeRetry(
          retryDelay(response.headers.get("Retry-After"), attempt),
          options.signal,
        );
        continue;
      }

      validateOsmXml(
        xml,
        response.headers.get("Content-Type"),
        response.status,
      );
      return {
        xml,
        metadata: {
          fetchedAt: new Date().toISOString(),
          endpoint,
          boundary: JSON.stringify(boundary.geometry),
        },
      };
    } catch (error) {
      if (error instanceof OverpassRequestError) {
        if (!isRetryable(error)) {
          throw error;
        }
        if (attempt == MAX_ATTEMPTS) {
          throw withPreviousFailures(
            error,
            previousFailures,
            endpointUrl.hostname,
          );
        }
        previousFailures.push(
          `Attempt ${attempt} (${endpointUrl.hostname}): ${error.message}`,
        );
        await waitBeforeRetry(retryDelay(null, attempt), options.signal);
        continue;
      }

      if (options.signal?.aborted) {
        throw new OverpassRequestError(
          "The Overpass request was cancelled.",
          "cancelled",
        );
      }

      const requestError = new OverpassRequestError(
        "Could not reach Overpass. Check your connection; a browser network or CORS restriction may also be involved.",
        "network",
      );
      if (attempt == MAX_ATTEMPTS) {
        throw withPreviousFailures(
          requestError,
          previousFailures,
          endpointUrl.hostname,
        );
      }
      previousFailures.push(
        `Attempt ${attempt} (${endpointUrl.hostname}): ${requestError.message}`,
      );
      await waitBeforeRetry(retryDelay(null, attempt), options.signal);
    }
  }

  throw new Error("Overpass request ended unexpectedly.");
}

export async function loadOrFetchOsmSnapshot(
  projectID: ProjectID,
  boundary: Feature<Polygon | MultiPolygon>,
  options: {
    storage?: Pick<OsmSnapshotStorage, "get" | "put">;
    onStatus?: OverpassStatus;
    signal?: AbortSignal;
  } = {},
): Promise<{
  bytes: Uint8Array<ArrayBufferLike>;
  cacheWarning?: string;
  uncachedSnapshot?: OsmSnapshot;
}> {
  const storage = options.storage ?? osmSnapshotStorage;
  let storageWarning: string | undefined;

  try {
    const cached = await storage.get(projectID);
    if (cached) {
      try {
        validateOsmXml(new TextDecoder().decode(cached.bytes));
      } catch {
        throw new OsmSnapshotStorageError(
          "The saved OSM snapshot is not valid OSM XML.",
          "corrupt",
        );
      }
      return { bytes: cached.bytes };
    }
  } catch (error) {
    if (!(error instanceof OsmSnapshotStorageError)) {
      throw error;
    }
    if (error.kind == "corrupt") {
      throw error;
    }
    storageWarning = `Could not read the local OSM snapshot: ${errorMessage(error)}`;
  }

  let fetched: Awaited<ReturnType<typeof fetchOsmXml>>;
  try {
    fetched = await fetchOsmXml(boundary, options);
  } catch (error) {
    if (!storageWarning) {
      throw error;
    }

    const requestMessage = errorMessage(error);
    if (error instanceof OverpassRequestError) {
      throw new OverpassRequestError(
        `${requestMessage} ${storageWarning}`,
        error.kind,
        error.status,
      );
    }
    throw new Error(`${requestMessage} ${storageWarning}`);
  }

  const bytes = new TextEncoder().encode(fetched.xml);
  let uncachedSnapshot: OsmSnapshot | undefined;
  try {
    await storage.put(projectID, bytes, fetched.metadata);
    storageWarning = undefined;
  } catch (error) {
    const writeWarning = `Could not save the OSM snapshot locally: ${errorMessage(error)}`;
    uncachedSnapshot = { bytes, metadata: fetched.metadata };
    storageWarning = storageWarning
      ? `${storageWarning} ${writeWarning}`
      : writeWarning;
  }

  return {
    bytes,
    cacheWarning: storageWarning,
    uncachedSnapshot,
  };
}

async function fetchWithTimeout(
  url: string,
  parentSignal?: AbortSignal,
  init?: RequestInit,
): Promise<{ response: Response; xml: string }> {
  const controller = new AbortController();
  let timedOut = false;
  const abortFromParent = () => controller.abort();
  parentSignal?.addEventListener("abort", abortFromParent, { once: true });

  const timeout = window.setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, REQUEST_TIMEOUT_MS);

  try {
    const response = await fetch(url, { ...init, signal: controller.signal });
    const xml = await response.text();
    if (parentSignal?.aborted) {
      throw new OverpassRequestError(
        "The Overpass request was cancelled.",
        "cancelled",
      );
    }
    if (timedOut) {
      throw new OverpassRequestError(
        "The Overpass request timed out.",
        "timeout",
      );
    }
    return { response, xml };
  } catch (error) {
    if (parentSignal?.aborted) {
      throw new OverpassRequestError(
        "The Overpass request was cancelled.",
        "cancelled",
      );
    }
    if (timedOut) {
      throw new OverpassRequestError(
        "The Overpass request timed out.",
        "timeout",
      );
    }
    throw error;
  } finally {
    window.clearTimeout(timeout);
    parentSignal?.removeEventListener("abort", abortFromParent);
  }
}

function validateOsmXml(
  xml: string,
  contentType: string | null = null,
  status?: number,
): void {
  if (!xml.trim()) {
    throw new OverpassRequestError(
      "Overpass returned an empty response.",
      "invalid-response",
    );
  }

  const document = new DOMParser().parseFromString(xml, "application/xml");
  if (
    document.documentElement.localName !== "osm" ||
    document.querySelector("parsererror")
  ) {
    const responseType = /^\s*(?:<!doctype\s+html|<html\b)/i.test(xml)
      ? "an HTML page"
      : "content that is not OSM XML";
    const htmlDocument =
      responseType == "an HTML page"
        ? new DOMParser().parseFromString(xml, "text/html")
        : undefined;
    const title = htmlDocument?.title.trim();
    const excerpt = htmlDocument?.body?.textContent
      ?.replace(/\s+/g, " ")
      .trim()
      .slice(0, 160);
    const details = [
      status === undefined ? undefined : `HTTP ${status}`,
      contentType ?? undefined,
      title ? `page title "${title.slice(0, 120)}"` : undefined,
      excerpt ? `response excerpt "${excerpt}"` : undefined,
    ]
      .filter(Boolean)
      .join(", ");
    throw new OverpassRequestError(
      `Overpass returned ${responseType}${details ? ` (${details})` : ""}.`,
      "invalid-response",
    );
  }

  const remark = document.querySelector("remark");
  if (remark?.textContent?.trim()) {
    throw new OverpassRequestError(
      `Overpass could not complete the query: ${remark.textContent.trim().slice(0, 240)}`,
      "invalid-response",
    );
  }
}

function isRetryable(error: OverpassRequestError): boolean {
  return (
    error.kind == "network" ||
    error.kind == "timeout" ||
    error.kind == "invalid-response" ||
    error.status == 408 ||
    error.status == 429 ||
    (error.status !== undefined && error.status >= 500)
  );
}

function retryDelay(retryAfter: string | null, attempt: number): number {
  if (retryAfter) {
    const seconds = Number(retryAfter);
    const retryAt = Number.isNaN(seconds)
      ? Date.parse(retryAfter) - Date.now()
      : seconds * 1000;
    if (Number.isFinite(retryAt) && retryAt >= 0) {
      return Math.min(retryAt, MAX_RETRY_DELAY_MS);
    }
  }
  return Math.min(1000 * 2 ** (attempt - 1), MAX_RETRY_DELAY_MS);
}

function withPreviousFailures(
  error: OverpassRequestError,
  previousFailures: string[],
  endpoint?: string,
): OverpassRequestError {
  if (previousFailures.length == 0 && !endpoint) {
    return error;
  }
  const endpointDetail = endpoint ? ` Endpoint: ${endpoint}.` : "";
  const failureDetail =
    previousFailures.length > 0
      ? ` Previous attempts: ${previousFailures.join("; ")}.`
      : "";
  return new OverpassRequestError(
    `${error.message}${endpointDetail}${failureDetail}`,
    error.kind,
    error.status,
  );
}

function waitBeforeRetry(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) {
    return Promise.reject(
      new OverpassRequestError(
        "The Overpass request was cancelled.",
        "cancelled",
      ),
    );
  }

  return new Promise((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      signal?.removeEventListener("abort", abort);
      resolve();
    }, ms);
    const abort = () => {
      window.clearTimeout(timeout);
      signal?.removeEventListener("abort", abort);
      reject(
        new OverpassRequestError(
          "The Overpass request was cancelled.",
          "cancelled",
        ),
      );
    };
    signal?.addEventListener("abort", abort, { once: true });
  });
}

function requestResult<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () =>
      reject(
        new OsmSnapshotStorageError(
          `Could not read the local OSM snapshot: ${request.error?.message ?? "unknown IndexedDB error"}`,
          "unavailable",
        ),
      );
  });
}

function transactionResult(transaction: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    transaction.oncomplete = () => resolve();
    transaction.onerror = () =>
      reject(
        new OsmSnapshotStorageError(
          `Could not save the local OSM snapshot: ${transaction.error?.message ?? "unknown IndexedDB error"}`,
          "unavailable",
        ),
      );
    transaction.onabort = () =>
      reject(
        new OsmSnapshotStorageError(
          `Could not save the local OSM snapshot: ${transaction.error?.message ?? "transaction aborted"}`,
          "unavailable",
        ),
      );
  });
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
