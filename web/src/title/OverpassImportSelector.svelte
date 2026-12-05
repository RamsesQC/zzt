<script lang="ts">
  import type { Feature, Polygon } from "geojson";
  import { PolygonControls, PolygonTool } from "maplibre-draw-polygon";
  import type { Map } from "maplibre-gl";
  import { onDestroy } from "svelte";
  import { Checkbox, downloadGeneratedFile } from "svelte-utils";
  import {
    fetchOsmXml,
    OverpassRequestError,
    type OsmSnapshotMetadata,
  } from "./osmSnapshot";

  interface Props {
    map: Map | undefined;
    onOsmXml: (
      xml: string,
      boundary: Feature<Polygon>,
      metadata: OsmSnapshotMetadata,
    ) => void | Promise<void>;
    onloading?: (message: string) => void;
    onerror?: (message: string) => void;
  }

  let { map, onOsmXml, onloading, onerror }: Props = $props();
  let polygonTool = $state<PolygonTool | null>(null);
  let saveCopy = $state(false);
  let failedBoundary = $state<Feature<Polygon> | null>(null);
  let activeRequest: AbortController | undefined;

  onDestroy(() => {
    activeRequest?.abort();
    polygonTool?.tearDown();
  });

  async function importPolygon(boundary: Feature<Polygon>) {
    activeRequest?.abort();
    const controller = new AbortController();
    activeRequest = controller;

    try {
      const result = await fetchOsmXml(boundary, {
        signal: controller.signal,
        onStatus: (message) => onloading?.(message),
      });
      failedBoundary = null;
      if (saveCopy) {
        downloadGeneratedFile("osm.xml", result.xml);
      }
      await onOsmXml(result.xml, boundary, result.metadata);
    } catch (error) {
      if (
        !(error instanceof OverpassRequestError && error.kind == "cancelled") &&
        !(error instanceof Error && error.name == "AbortError")
      ) {
        failedBoundary = boundary;
        onerror?.(error instanceof Error ? error.message : String(error));
      }
    } finally {
      if (activeRequest == controller) {
        activeRequest = undefined;
        onloading?.("");
      }
    }
  }

  function importCurrentView() {
    if (!map) {
      return;
    }
    if (map.getZoom() < 13) {
      onerror?.("Zoom in more to import.");
      return;
    }

    const bounds = map.getBounds();
    const boundary: Feature<Polygon> = {
      type: "Feature",
      properties: {},
      geometry: {
        type: "Polygon",
        coordinates: [
          [
            [bounds.getWest(), bounds.getSouth()],
            [bounds.getWest(), bounds.getNorth()],
            [bounds.getEast(), bounds.getNorth()],
            [bounds.getEast(), bounds.getSouth()],
            [bounds.getWest(), bounds.getSouth()],
          ],
        ],
      },
    };
    void importPolygon(boundary);
  }

  function startPolygonTool() {
    if (!map) {
      return;
    }
    polygonTool = new PolygonTool(map);
    polygonTool.startNew();
    polygonTool.addEventListenerSuccess((boundary) => {
      polygonTool = null;
      void importPolygon(boundary);
    });
    polygonTool.addEventListenerFailure(() => {
      polygonTool = null;
    });
  }

  function retryFailedImport() {
    if (failedBoundary) {
      void importPolygon(failedBoundary);
    }
  }
</script>

{#if polygonTool}
  <PolygonControls {polygonTool} />
{:else}
  <button class="btn btn-primary" type="button" onclick={importCurrentView}>
    Import current view
  </button>

  <p class="fst-italic my-3">or...</p>

  <button class="btn btn-primary" type="button" onclick={startPolygonTool}>
    Draw an area to import on the map
  </button>
{/if}

{#if failedBoundary}
  <button
    class="btn btn-outline-primary mt-2"
    type="button"
    onclick={retryFailedImport}
  >
    Retry import for last area
  </button>
{/if}

<Checkbox bind:checked={saveCopy}>
  Save a copy of the osm.xml after importing
</Checkbox>
