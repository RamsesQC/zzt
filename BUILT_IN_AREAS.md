# Curated built-in areas

## Purpose

Built-in areas provide a curated, reproducible way to open selected places
without requesting their OSM data from Overpass at run time. They are useful
for frequently used areas, demos, deterministic development, and places where
stable prepackaged data is preferable to a live query.

Built-in areas and project-local OSM snapshots solve related but different
problems:

- A built-in is a centrally published area available to every user.
- A project-local snapshot preserves the exact OSM input for one custom
  project in one browser profile.

The snapshot work is the first implementation priority. Adding a city to the
built-in catalog is independent and should not be required to support arbitrary
custom projects.

## Existing built-in paths

The app currently has multiple asset paths; they should not be conflated.

### Global/example areas

- The selectable global areas are listed in the hosted
  `severance_pbfs/areas.json` catalog.
- Each entry identifies a study area by name and a catalog group (shown as an
  optgroup in the selector).
- Selecting an area creates a project with that `study_area_name`.
- `web/src/title/loader.ts` downloads
  `severance_pbfs/v2/<study-area>.osm.pbf` and
  `boundaries/<study-area>.geojson`.
- `bin/download-local-test-data.sh` demonstrates the local asset layout and
  downloads a small test/demo subset.

The catalog and production assets are hosted outside the checked-in
`web/public` tree, so this repository does not by itself contain the complete
publication workflow or credentials.

### England and Scotland

England and Scotland use prebuilt serialized MapModel files rather than the
global/example PBF path:

- England data preparation is described in
  `data_prep/england/README.md`.
- Scotland data preparation is described in
  `data_prep/scotland/README.md`.
- The data-preparation executable writes compressed `.bin.gz` models, and the
  loader downloads those country-specific model assets.

These pipelines also prepare demand/context data that a simple global PBF
built-in does not necessarily contain.

## Adding a global/example built-in

The existing global/example pattern is the appropriate starting point for a
curated area that needs the normal LTN editing features but not custom demand
or country-specific contextual data.

1. **Choose and prepare a study-area boundary.** Store it as valid GeoJSON
   using WGS84 coordinates. Ensure the polygon is suitable for the app's
   Overpass query and for clipping OSM data. Use a concise, stable, URL-safe
   area identifier for filenames and project `study_area_name`.
2. **Prepare the OSM extract.** Obtain the appropriate OSM source, clip it to
   the area using the repository's existing PBF/extract tooling where
   applicable, and validate that the extract includes the features the backend
   needs. The runtime loader expects a PBF for this built-in path.
3. **Validate locally.** Place the PBF at
   `web/public/severance_pbfs/v2/<id>.osm.pbf` and boundary at
   `web/public/boundaries/<id>.geojson`, then verify selecting the entry loads
   the map without Overpass.
4. **Publish the assets.** Upload both files to the corresponding hosted
   asset paths. Follow the asset hosting process and access controls used by
   the maintainers; do not assume production assets are served directly from
   this repository.
5. **Publish the catalog entry.** Add the area under the desired group in
   `severance_pbfs/areas.json`, preserving the existing catalog shape and
   identifier convention. The current catalog is hosted, so coordinate its
   update with the asset publisher.
6. **Keep local development useful.** If the area should be available offline
   to developers or in tests, add its downloads to
   `bin/download-local-test-data.sh` (or the appropriate local data script).
7. **Verify and document provenance.** Record the OSM extract date/source and
   boundary source in an appropriate data note. Check attribution and license
   obligations for all inputs.

The exact hosting upload command and authoritative catalog source are not
documented in this repository. Confirm those details with the asset
maintainers before publishing.

## When to use a built-in

A built-in is a good fit when:

- many users need the same area;
- a stable and reproducible extract is valuable;
- the area has been checked for useful LTN boundaries and roads;
- maintainers can keep the assets and catalog entry available.

Prefer a custom-area project plus its local snapshot when:

- the user is exploring an arbitrary area;
- the area is private, temporary, or not worth curating centrally;
- users need the exact OSM input retained for their own work.

Do not add an area as a built-in merely to work around an Overpass outage for
one user's custom project. Snapshot caching addresses that broader reliability
need without requiring every study area to be centrally curated.

## Acceptance criteria for a new built-in

- The area appears under the expected catalog group and label.
- Selecting it creates/opens a project without an Overpass request.
- The PBF, boundary, and catalog identifier agree and are available at their
  documented asset URLs.
- The loaded boundary fits the intended map extent and road coverage is
  appropriate.
- The area works with the normal neighbourhood creation and editing flow.
- Local test/development setup is updated when the area is intended for those
  workflows.
- Data source date, provenance, and licensing requirements are recorded.

