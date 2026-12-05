import type { Feature, MultiPolygon, Polygon } from "geojson";
import { RouteTool } from "route-snapper-ts";
import { fetchWithProgress } from "svelte-utils";
import { emptyGeojson } from "svelte-utils/map";
import { get, writable, type Writable } from "svelte/store";
import { refreshLoadingScreen, safeFetch } from "../common";
import { routeTool } from "../common/draw_area/stores";
import {
  type ProjectFeatureCollection,
  type ProjectID,
} from "../common/ProjectStorage";
import {
  assetUrl,
  backend,
  currentProjectID,
  map,
  metricBuckets,
  projectStorage,
} from "../stores";
import { Backend } from "../wasm";
import {
  loadOrFetchOsmSnapshot,
  osmSnapshotStorage,
  type OsmSnapshot,
} from "./osmSnapshot";

export let loadingMessage = writable("");
export let loadingProgress: Writable<number | null> = writable(null);

/**
 * Loads an existing project by its ID. Changes loadingMessage and
 * loadingProgress stores along the way.
 */
export async function loadProject(projectID: ProjectID): Promise<boolean> {
  let project = get(projectStorage).project(projectID);
  let succeeded = false;
  try {
    console.time("get input files");
    let {
      osmBuffer,
      boundary,
      mapModelBuffer,
      cacheWarning,
      uncachedSnapshot,
    } = await getInputFiles(projectID, project);
    console.timeEnd("get input files");
    loadingMessage.set("Download finished, setting up project");
    // TODO The animation won't work, because we block the UI thread below
    loadingProgress.set(100);
    await refreshLoadingScreen();

    console.time("load");
    backend.set(
      new Backend(
        mapModelBuffer ? new Uint8Array(mapModelBuffer) : undefined,
        osmBuffer ? new Uint8Array(osmBuffer) : undefined,
        boundary,
        project.app_focus,
        project.study_area_name,
        project.project_name,
        project.db_schema_version,
      ),
    );
    // TODO Rename savefile -> project? Or combine this call with the constructor?
    get(backend)!.loadSavefile(project);
    currentProjectID.set(projectID);
    console.timeEnd("load");
    afterProjectLoaded(projectID);
    while (
      uncachedSnapshot &&
      cacheWarning &&
      window.confirm(
        `The project opened, but its OSM data could not be cached locally. Retry saving the snapshot?\n\n${cacheWarning}`,
      )
    ) {
      try {
        await osmSnapshotStorage.put(
          projectID,
          uncachedSnapshot.bytes,
          uncachedSnapshot.metadata,
        );
        cacheWarning = undefined;
        uncachedSnapshot = undefined;
      } catch (error) {
        cacheWarning = error instanceof Error ? error.message : String(error);
      }
    }
    if (cacheWarning) {
      window.alert(
        `The project opened, but its OSM data could not be cached locally. Reopening may require another Overpass request.\n\n${cacheWarning}`,
      );
    }
    succeeded = true;
  } catch (err) {
    window.alert(`Couldn't open project: ${err}`);
    currentProjectID.set(undefined);
  }

  loadingMessage.set("");
  loadingProgress.set(null);
  return succeeded;
}

// Returns input needed to set up the LTN backend, either from pre-hosted files
// or from Overpass.
async function getInputFiles(
  projectID: ProjectID,
  project: ProjectFeatureCollection,
): Promise<{
  // Either these two are present
  osmBuffer?: Uint8Array<ArrayBufferLike>;
  boundary?: Feature<Polygon | MultiPolygon>;
  // Or this one
  mapModelBuffer?: Uint8Array<ArrayBufferLike>;
  cacheWarning?: string;
  uncachedSnapshot?: OsmSnapshot;
}> {
  if (project.app_focus == "cnt") {
    let mapModelBuffer = await download(
      assetUrl(`cnt/maps_v4/${project.study_area_name}.bin.gz`),
    );
    return { mapModelBuffer };
  } else if (project.app_focus == "england") {
    let mapModelBuffer = await download(
      assetUrl(`england/maps_v4/${project.study_area_name}.bin.gz`),
    );
    return { mapModelBuffer };
  } else if (project.study_area_name) {
    let osmBuffer = await download(
      assetUrl(`severance_pbfs/v2/${project.study_area_name}.osm.pbf`),
    );

    let resp = await safeFetch(
      assetUrl(`boundaries/${project.study_area_name}.geojson`),
    );
    let boundary = await resp.json();

    return { osmBuffer, boundary };
  } else {
    let boundary = project.features.find(
      (f: Feature) => f.properties!.kind == "study_area_boundary",
    ) as Feature<Polygon | MultiPolygon>;
    if (!boundary) {
      throw new Error("Custom project is missing its study-area boundary.");
    }
    const result = await loadOrFetchOsmSnapshot(projectID, boundary, {
      onStatus: (message) => loadingMessage.set(message),
    });
    return {
      osmBuffer: result.bytes,
      boundary,
      cacheWarning: result.cacheWarning,
      uncachedSnapshot: result.uncachedSnapshot,
    };
  }
}

async function download(url: string): Promise<Uint8Array> {
  console.log(`Grabbing ${url}`);
  loadingMessage.set(`Downloading ${url}`);
  return await fetchWithProgress(url, (p) => loadingProgress.set(p));
}

export function afterProjectLoaded(projectID: ProjectID) {
  // The stores are unused; the WASM API is used directly. This TS wrapper is unused.
  routeTool.set(
    new RouteTool(
      get(map)!,
      get(backend)!.toRouteSnapper(),
      writable(emptyGeojson()),
      writable(true),
      writable(0),
    ),
  );
  get(map)!.fitBounds(get(backend)!.getBounds(), { duration: 500 });

  // If there are no buckets defined for this project, then leave at the default value
  let buckets = get(backend)!.getMetricBuckets();
  if (buckets) {
    metricBuckets.set(buckets);
  }

  // Update the URL
  let url = new URL(window.location.href);
  url.searchParams.set("project", projectID);
  window.history.replaceState(null, "", url.toString());
}
