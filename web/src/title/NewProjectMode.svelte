<script lang="ts">
  import type { Feature, Polygon } from "geojson";
  import { PolygonToolLayer } from "maplibre-draw-polygon";
  import { onMount } from "svelte";
  import { SplitComponent } from "svelte-utils/top_bar_layout";
  import { Loading, ModeLink, pageTitle, safeFetch } from "../common";
  import {
    appFocus,
    assetUrl,
    backend,
    currentProjectID,
    map,
    mode,
    projectStorage,
  } from "../stores";
  import { Backend } from "../wasm";
  import {
    afterProjectLoaded,
    loadingMessage,
    loadingProgress,
    loadProject,
  } from "./loader";
  import { osmSnapshotStorage, type OsmSnapshotMetadata } from "./osmSnapshot";
  import OverpassImportSelector from "./OverpassImportSelector.svelte";

  let newProjectName = $state("");
  let example: string | null = $state(null);
  let exampleAreas: [string, [string, string][]][] = $state([]);
  let loading = $state("");

  onMount(async () => {
    let resp = await safeFetch(assetUrl("severance_pbfs/areas.json"));
    exampleAreas = await resp.json();
  });

  async function gotXml(
    xml: string,
    boundary: Feature<Polygon>,
    metadata: OsmSnapshotMetadata,
  ) {
    loading = "Loading OSM";
    try {
      let studyAreaName = undefined;
      const osmBytes = new TextEncoder().encode(xml);
      $backend = new Backend(
        undefined,
        osmBytes,
        boundary,
        $appFocus,
        studyAreaName,
        newProjectName,
        $projectStorage.dbSchemaVersion,
      );

      const projectID = $projectStorage.createProject($backend.toSavefile());
      let snapshotWarning: string | undefined;
      try {
        await osmSnapshotStorage.put(projectID, osmBytes, metadata);
      } catch (error) {
        snapshotWarning =
          error instanceof Error ? error.message : String(error);
      }
      while (
        snapshotWarning &&
        window.confirm(
          `The project is imported, but its OSM data could not be cached locally. Retry saving the snapshot?\n\n${snapshotWarning}`,
        )
      ) {
        try {
          await osmSnapshotStorage.put(projectID, osmBytes, metadata);
          snapshotWarning = undefined;
        } catch (error) {
          snapshotWarning =
            error instanceof Error ? error.message : String(error);
        }
      }

      // Calling loadProject would immediately re-fetch OSM data from Overpass
      // and recreate the backend. Instead, just call some of the things
      // it does.
      $currentProjectID = projectID;
      afterProjectLoaded(projectID);
      $mode = { mode: "add-neighbourhood" };
      if (snapshotWarning) {
        window.alert(
          `The project was imported, but its OSM data could not be cached locally. Reopening may require another Overpass request.\n\n${snapshotWarning}`,
        );
      }
    } catch (err) {
      window.alert(`Couldn't create the project from OSM data: ${err}`);
    }
    loading = "";
  }

  export async function loadExample() {
    if (!example) {
      return;
    }

    let projectID;
    try {
      projectID = $projectStorage.createEmptyProject(newProjectName, example);
    } catch (err) {
      example = null;
      window.alert(`Couldn't create project: ${err}`);
      return;
    }
    if (await loadProject(projectID)) {
      $mode = { mode: "add-neighbourhood" };
    } else {
      example = null;
    }
  }
</script>

<Loading {loading} progress={100} />
<Loading loading={$loadingMessage} progress={$loadingProgress} />

<SplitComponent>
  {#snippet top()}
    <nav aria-label="breadcrumb">
      <ul>
        <li>
          <ModeLink mode={{ mode: "title" }} />
        </li>
        <li>{pageTitle($mode.mode)}</li>
      </ul>
    </nav>
  {/snippet}

  {#snippet left()}
    <div>
      <label>
        Project name:
        <input type="text" bind:value={newProjectName} />
      </label>
    </div>

    {#if newProjectName}
      <label>
        Load a built-in area:
        <select bind:value={example} onchange={() => loadExample()}>
          <option value=""></option>
          {#each exampleAreas as [country, areas]}
            <optgroup label={country}>
              {#each areas as [value, label]}
                <option {value}>{label}</option>
              {/each}
            </optgroup>
          {/each}
        </select>
      </label>

      <i>or...</i>

      <div>
        <OverpassImportSelector
          map={$map}
          onOsmXml={gotXml}
          onloading={(msg) => (loading = msg)}
          onerror={(msg) => window.alert(`Couldn't fetch OSM data: ${msg}`)}
        />
      </div>
    {/if}
  {/snippet}

  {#snippet main()}
    <PolygonToolLayer />
  {/snippet}
</SplitComponent>
