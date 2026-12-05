# Project-local OSM snapshots

## Purpose

Custom areas currently depend on Overpass both when they are first imported and
when a saved project is reopened. If Overpass is unavailable, rate-limited, or
slow, users can fail to create or reopen an otherwise valid project. If OSM
changes between sessions, edits may also be restored against different road
geometry.

This feature gives each custom project a stable OSM input snapshot. Reopening
the project should use the snapshot that was originally imported, not make a
new Overpass request. Fetching updated OSM data should be an explicit user
action, not an implicit side effect of opening the project.

## Current behavior

- `web/src/title/OverpassImportSelector.svelte` requests OSM XML for a drawn or
  current-view polygon using the shared helper in
  `web/src/title/osmSnapshot.ts`.
- A successful initial import stores the exact response in IndexedDB after
  creating the project. If storage fails, the user can retry the write or
  continue with a warning that reopening may require Overpass.
- When a custom project is reopened,
  `web/src/title/loader.ts` checks IndexedDB first. Legacy projects without a
  snapshot fetch from Overpass and then cache the response.
- Deleting a project also deletes its local OSM snapshot. If snapshot cleanup
  fails, the project is still deleted and the user is warned that cached bytes
  may remain.
- A corrupt cached snapshot is reported rather than silently overwritten.
- Built-in, England, and Scotland project loading paths are unchanged.
- The Overpass query is sent first to `overpass-api.de`. On transient server,
  network, or timeout failures, later attempts use the public
  `overpass.private.coffee` interpreter using POST. Localhost only serves the
  app; it does not proxy the request.

The cache is keyed by local project ID. It does not travel with a GeoJSON
export/import, and copying or importing a project may require a new Overpass
fetch. Snapshot refresh is not implemented yet.

Relevant existing persistence is `web/src/common/ProjectStorage.ts`
(`localStorage` for project GeoJSON), and project loading starts in
`web/src/title/loader.ts`.

## Desired behavior

1. A custom-area project becomes usable after its first successful OSM import.
2. The exact OSM input used to construct that project is retained and reused
   on subsequent opens.
3. Opening the project does not contact Overpass when a valid snapshot is
   available.
4. Built-in areas and England/Scotland prebuilt models keep their existing
   loading paths.
5. A user can explicitly request fresh OSM data. The app must warn that
   refreshing can change or split roads and may affect how existing edits map
   onto the network.
6. Failures are understandable and diagnosable without requiring users to open
   developer tools.

## Storage design

### Recommendation

Store OSM response bytes in IndexedDB, separate from the relatively small
GeoJSON project record in `localStorage`. Keep a snapshot metadata record
associated with the project, including:

- snapshot format and version;
- creation time;
- Overpass endpoint;
- source boundary or a boundary fingerprint;
- response format (initially OSM XML);
- byte length, and optionally a checksum for detecting incomplete/corrupt
  data.

Do not store raw OSM bytes in `localStorage`: browser quota is limited, storage
is synchronous, and the project may also contain multiple named configuration
savefiles.

Use an atomic IndexedDB transaction for storing the data and its metadata. A
failed write must be reported; do not mark the project as cached or silently
fall back to the network. On read, verify the record and report a useful error
if it is missing or corrupt.

### Project export/import

IndexedDB is local to one browser profile and is not included in the current
GeoJSON project export. To keep this initial slice bounded, treat export
portability as an explicit follow-up decision:

- **Local-cache first slice:** exported custom projects may need to fetch OSM
  again on another browser/device.
- **Portable project format:** later add a versioned archive/bundle containing
  the GeoJSON savefile and OSM snapshot. Avoid embedding large OSM payloads in
  the existing plain GeoJSON file by default.

The UI and documentation must not imply that a local-only snapshot travels
with a GeoJSON export.

## Loading and migration

Update custom-project loading so it:

1. Looks up the project's OSM snapshot in IndexedDB.
2. Constructs the backend using that snapshot and the saved study-area
   boundary when found.
3. Requests data from Overpass only when no snapshot exists, then stores the
   successful response before marking the project ready.
4. Clearly reports storage failures. If the OSM response was obtained but
   could not be cached, the app may allow the user to continue in the current
   session, but must tell them reopening may require another download and
   provide a retry-save action.
5. Leaves built-in (`study_area_name`), England, and Scotland loading unchanged.

Projects created before snapshots existed must continue to open. Their first
successful Overpass load should populate the cache. If that first load fails,
keep the project record intact and offer retry; do not delete the project or
silently replace its saved edits.

Define how projects created on older app versions are identified if project
IDs or schema migrations need adjustment. IndexedDB records without a
corresponding project should be eligible for later cleanup, but cleanup must
not risk deleting a snapshot still referenced by an existing project.

## Overpass reliability and user-facing errors

Use one shared Overpass request path for both initial import and cache-miss
loading. `web/src/title/osmSnapshot.ts` now owns that request path and
`OverpassImportSelector.svelte` uses it instead of the package component's
internal fetch. Keep new Overpass call sites on this helper.

The request helper:

- check `response.ok` and include the HTTP status in a concise user-visible
  error;
- handle Overpass `429` and transient `5xx` responses with a small bounded
  retry policy, honoring `Retry-After` when supplied;
- fail over from `overpass-api.de` to `overpass.private.coffee` for transient
  server, network, timeout, and non-OSM response failures, and record which
  endpoint succeeded;
- avoid retrying ordinary client errors such as invalid queries;
- support a finite timeout and allow cancellation when the user leaves the
  import flow;
- identify likely network/CORS failures separately from HTTP responses, while
  noting that browsers may not reveal the underlying cause;
- validate that a successful response is non-empty and appears to be OSM XML
  before passing it to the backend;
- avoid logging the full response body or saving an invalid response as a
  snapshot.

Shows progress while retrying. HTTP status, timeout, network/CORS, invalid XML,
and storage errors are surfaced to the user. The successful endpoint is retained in snapshot metadata; the full query
string and OSM payload are not logged.

If requests fail repeatedly, a user can retry from the import UI. A failed
request is not presented as a successfully loaded project.

## Refresh semantics

Refreshing replaces the project's local OSM snapshot only after the new
response has been fetched, validated, and stored successfully. Keep the prior
snapshot if any stage fails. Warn before refresh, and make clear that
geographic edits are matched to roads in the new data and may not map exactly
if roads have changed.

The original OSM baseline for a given project is the retained snapshot.
Refreshing explicitly establishes a new baseline; it must not happen as a
hidden consequence of project open, autosave, or scenario restore.

## Acceptance criteria

- After successful custom-area import, the project has a readable OSM
  snapshot in IndexedDB.
- Reopening that project uses the cached snapshot and makes no Overpass request.
- Deleting a project removes its associated snapshot from IndexedDB.
- A legacy custom project populates its cache after its next successful load.
- Overpass HTTP failures, timeout/network failures, invalid/empty responses,
  and snapshot storage failures are reported distinctly enough to guide a
  retry.
- Transient service failures receive only bounded retries; permanent errors do
  not loop.
- A transient failure of the primary Overpass endpoint causes bounded
  failover attempts to the secondary public endpoint.
- A failed refresh leaves the previous working snapshot intact.
- Missing/corrupt cache data produces an explicit error or a deliberate,
  user-visible recovery path.
- Existing project GeoJSON and named configurations continue to load and
  autosave without putting OSM payload bytes into `localStorage`.
- Built-in, England, and Scotland projects continue to use their existing
  asset/model paths.
- Tests cover snapshot storage/read, cache hit, legacy cache miss, failed
  fetch, failed write, and refresh preserving the old snapshot on failure.

## Suggested implementation order

1. **Implemented:** Add a shared Overpass request helper, response validation,
   bounded retries, timeout/cancellation, and initial-import error handling.
2. **Implemented:** Add versioned IndexedDB storage keyed by project ID.
3. **Implemented:** Cache successful imports and use the cache on project
   reopen, including legacy cache misses.
4. **Implemented:** Report cache-write failures and allow a user-driven retry.
5. Add explicit snapshot refresh behavior, replacing the cached baseline only
   after a successful fetch and write.
6. Decide and implement portable snapshot export/import separately.
