<script lang="ts">
  import type { FeatureCollection, LineString, Point } from "geojson";
  import type { MapMouseEvent } from "maplibre-gl";
  import {
    FillLayer,
    GeoJSON,
    LineLayer,
    MapEvents,
    Marker,
    Popup,
    SymbolLayer,
  } from "svelte-maplibre";
  import { SplitComponent } from "svelte-utils/top_bar_layout";
  import BackButton from "./BackButton.svelte";
  import {
    layerId,
    Loading,
    ModeLink,
    pageTitle,
    prettyPrintDistance,
    prettyPrintTime,
    refreshLoadingScreen,
  } from "./common";
  import CompareConfigurationSelector from "./common/CompareConfigurationSelector.svelte";
  import { colorByCellColor, ModalFilterLayer } from "./layers";
  import {
    backend,
    comparisonConfiguration,
    currentNeighbourhoodName,
    currentProjectID,
    mode,
    mutationCounter,
    projectStorage,
    savedConfigurationMutation,
  } from "./stores";
  import type {
    GatewayAggregate,
    GatewayAnalysisResult,
    GatewayRoadPosition,
    RenderNeighbourhoodOutput,
  } from "./wasm";

  interface ResultRoadProperties {
    road: number;
    segment_id: string;
    length_m: number;
    has_comparable_combined: boolean;
    outbound_delta_time_s: number | null;
    outbound_delta_distance_m: number | null;
    inbound_delta_time_s: number | null;
    inbound_delta_distance_m: number | null;
    combined_delta_time_s: number | null;
    combined_delta_distance_m: number | null;
    combined_coverage: number | null;
  }

  let neighbourhood: RenderNeighbourhoodOutput =
    $backend!.renderNeighbourhood();
  let neighbourhoodBoundary = $backend!.renderNeighbourhoodBoundary();
  let selectedGateways = $state<GatewayRoadPosition[]>([]);
  let analysis = $state<GatewayAnalysisResult | undefined>();
  let analysisError = $state<string | undefined>();
  let loading = $state("");
  let workbookMetadata = $derived.by(() => {
    $savedConfigurationMutation;
    const activeConfiguration = $currentProjectID
      ? $projectStorage.activeConfiguration($currentProjectID)
      : undefined;
    const comparison = $comparisonConfiguration;
    const selectedBaseline =
      comparison && comparison.projectID == $currentProjectID
        ? comparison.name
        : undefined;
    return {
      neighbourhoodName: $currentNeighbourhoodName ?? "Unnamed neighbourhood",
      baselineName: selectedBaseline ?? "Original OSM baseline",
      comparisonName: activeConfiguration ?? "Current active edits",
    };
  });

  let roadFeatures = $derived.by(() => ({
    type: "FeatureCollection" as const,
    features: neighbourhood.features.flatMap((feature) => {
      if (
        feature.geometry.type != "LineString" ||
        !("road" in feature.properties) ||
        (feature.properties.kind != "interior_road" &&
          feature.properties.kind != "main_road")
      ) {
        return [];
      }
      return [
        {
          type: "Feature" as const,
          geometry: feature.geometry,
          properties: {
            road: feature.properties.road,
            kind: feature.properties.kind,
          },
        },
      ];
    }),
  }));
  let resultRoads = $derived.by(
    (): FeatureCollection<LineString, ResultRoadProperties> => {
      if (!analysis) {
        return { type: "FeatureCollection", features: [] };
      }

      const summariesByRoad = new Map(
        analysis.segments.map((segment) => [segment.segment_road, segment]),
      );
      const features = roadFeatures.features.flatMap((feature) => {
        const summary = summariesByRoad.get(feature.properties.road);
        if (!summary) {
          return [];
        }
        return [
          {
            type: "Feature" as const,
            geometry: feature.geometry,
            properties: {
              road: summary.segment_road,
              segment_id: summary.segment_id,
              length_m: summary.length_m,
              has_comparable_combined:
                summary.combined.mean_delta_time_s != null,
              outbound_delta_time_s: summary.outbound.mean_delta_time_s,
              outbound_delta_distance_m: summary.outbound.mean_delta_distance_m,
              inbound_delta_time_s: summary.inbound.mean_delta_time_s,
              inbound_delta_distance_m: summary.inbound.mean_delta_distance_m,
              combined_delta_time_s: summary.combined.mean_delta_time_s,
              combined_delta_distance_m: summary.combined.mean_delta_distance_m,
              combined_coverage: summary.combined.length_weighted_coverage,
            },
          },
        ];
      });

      return { type: "FeatureCollection", features };
    },
  );

  let labels = $derived.by(
    (): FeatureCollection<Point, { label: string }> => ({
      type: "FeatureCollection",
      features: analysis
        ? analysis.segments.map((segment) => ({
            type: "Feature" as const,
            geometry: {
              type: "Point" as const,
              coordinates: segment.center,
            },
            properties: { label: segment.segment_id },
          }))
        : [],
    }),
  );

  let absoluteMaxDelta = $derived.by(() => {
    const deltas =
      analysis?.segments
        .map((segment) => segment.combined.mean_delta_time_s)
        .filter((value): value is number => value != null) ?? [];
    return Math.max(1, ...deltas.map(Math.abs));
  });

  function addGateway(event: MapMouseEvent) {
    const target = event.originalEvent.target;
    if (target instanceof Element && target.closest(".gateway-marker")) {
      return;
    }

    try {
      const gateway = $backend!.snapGateway(event.lngLat);
      if (
        selectedGateways.some(
          (selected) =>
            selected.road_id == gateway.road_id &&
            Math.abs(selected.percent_along - gateway.percent_along) < 1e-8,
        )
      ) {
        analysisError = "That gateway location is already selected.";
        return;
      }
      selectedGateways = [...selectedGateways, gateway];
      analysis = undefined;
      analysisError = undefined;
    } catch (error) {
      analysisError = error instanceof Error ? error.message : String(error);
    }
  }

  function removeGateway(index: number) {
    selectedGateways = selectedGateways.filter((_, idx) => idx != index);
    analysis = undefined;
    analysisError = undefined;
  }

  async function analyze() {
    if (selectedGateways.length == 0) {
      return;
    }

    loading = "Calculating gateway routes";
    analysis = undefined;
    analysisError = undefined;
    await refreshLoadingScreen();
    try {
      analysis = $backend!.calculateGatewayAnalysis(selectedGateways);
    } catch (error) {
      analysisError = error instanceof Error ? error.message : String(error);
    } finally {
      loading = "";
    }
  }

  async function exportWorkbook() {
    if (!analysis) {
      return;
    }

    loading = "Building spreadsheet";
    analysisError = undefined;
    await refreshLoadingScreen();
    try {
      const { createGatewayAnalysisWorkbook } = await import(
        "./gatewayAnalysisWorkbook"
      );
      const workbook = createGatewayAnalysisWorkbook(
        analysis,
        workbookMetadata,
      );
      const buffer = await workbook.xlsx.writeBuffer();
      const blob = new Blob([buffer], {
        type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
      });
      const url = URL.createObjectURL(blob);
      const link = document.createElement("a");
      const safeName = workbookMetadata.neighbourhoodName
        .normalize("NFKD")
        .replace(/[\u0300-\u036f]/g, "")
        .replace(/[^a-zA-Z0-9_-]+/g, "-")
        .replace(/^-+|-+$/g, "");
      link.href = url;
      link.download = `gateway-analysis-${safeName || "neighbourhood"}-${new Date().toISOString().slice(0, 10)}.xlsx`;
      try {
        document.body.appendChild(link);
        link.click();
      } finally {
        link.remove();
        window.setTimeout(() => URL.revokeObjectURL(url), 0);
      }
    } catch (error) {
      analysisError = `Couldn't create spreadsheet: ${error instanceof Error ? error.message : String(error)}`;
    } finally {
      loading = "";
    }
  }

  function formatSigned(
    value: number | null,
    formatter: (value: number) => string,
  ): string {
    if (value == null || !Number.isFinite(value)) {
      return "Unavailable";
    }
    if (value > 0) {
      return `+${formatter(value)}`;
    }
    if (value < 0) {
      return `-${formatter(-value)}`;
    }
    return formatter(0);
  }

  function formatCoverage(aggregate: GatewayAggregate): string {
    if (aggregate.length_weighted_coverage == null) {
      return "Unavailable";
    }
    return `${Math.round(aggregate.length_weighted_coverage * 100)}% (${aggregate.comparable_pairs}/${aggregate.eligible_pairs} pairs)`;
  }

  $effect(() => {
    $mutationCounter;
    analysis = undefined;
    analysisError = undefined;
  });
</script>

<Loading {loading} />

<SplitComponent>
  {#snippet top()}
    <nav aria-label="breadcrumb">
      <ul>
        <li><ModeLink mode={{ mode: "title" }} /></li>
        <li><ModeLink mode={{ mode: "pick-neighbourhood" }} /></li>
        <li><ModeLink mode={{ mode: "neighbourhood" }} /></li>
        <li>{pageTitle($mode.mode)}</li>
      </ul>
    </nav>
  {/snippet}

  {#snippet left()}
    <BackButton mode={{ mode: "neighbourhood" }} />
    <p>
      Compare average additional travel time and distance from neighborhood
      street segments to selected gateways, and in the reverse direction.
      Segment lengths are weighted in meters; results are not demand-weighted.
    </p>
    <CompareConfigurationSelector />

    <h3>Choose gateways</h3>
    <p>
      Click a drivable road outside the neighborhood boundary to place a gateway
      marker (X). The marker snaps to an eligible road within 50 meters. Roads
      inside the neighborhood and roads excluded from driving cannot be
      selected. Click a marker or its Remove button to remove it.
    </p>
    <p>Selected gateways: {selectedGateways.length}</p>
    {#if selectedGateways.length > 0}
      <ul>
        {#each selectedGateways as _gateway, index}
          <li>
            X{index + 1}
            <button class="secondary" onclick={() => removeGateway(index)}>
              Remove
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    <button
      class="outline"
      onclick={analyze}
      disabled={loading != "" || selectedGateways.length == 0}
    >
      Analyze
    </button>
    {#if analysisError}
      <p role="alert">{analysisError}</p>
    {/if}

    {#if analysis}
      <h3>Neighborhood results</h3>
      <table>
        <thead>
          <tr>
            <th>Change</th>
            <th>Outbound</th>
            <th>Inbound</th>
            <th>Both</th>
          </tr>
        </thead>
        <tbody>
          <tr>
            <th>Average time</th>
            <td>
              {formatSigned(
                analysis.summary.outbound.mean_delta_time_s,
                prettyPrintTime,
              )}
            </td>
            <td>
              {formatSigned(
                analysis.summary.inbound.mean_delta_time_s,
                prettyPrintTime,
              )}
            </td>
            <td>
              {formatSigned(
                analysis.summary.combined.mean_delta_time_s,
                prettyPrintTime,
              )}
            </td>
          </tr>
          <tr>
            <th>Average distance</th>
            <td>
              {formatSigned(
                analysis.summary.outbound.mean_delta_distance_m,
                prettyPrintDistance,
              )}
            </td>
            <td>
              {formatSigned(
                analysis.summary.inbound.mean_delta_distance_m,
                prettyPrintDistance,
              )}
            </td>
            <td>
              {formatSigned(
                analysis.summary.combined.mean_delta_distance_m,
                prettyPrintDistance,
              )}
            </td>
          </tr>
          <tr>
            <th>Length-weighted coverage</th>
            <td>{formatCoverage(analysis.summary.outbound)}</td>
            <td>{formatCoverage(analysis.summary.inbound)}</td>
            <td>{formatCoverage(analysis.summary.combined)}</td>
          </tr>
        </tbody>
      </table>
      <p>
        A negative change is an improvement. The combined result averages
        inbound and outbound deltas only where both directions are comparable.
      </p>
      <button class="outline" onclick={exportWorkbook} disabled={loading != ""}>
        Download Excel workbook
      </button>
      <ul>
        <li>
          Outbound became unreachable:
          {analysis.summary.outbound_status_counts.became_unreachable}
        </li>
        <li>
          Inbound became unreachable:
          {analysis.summary.inbound_status_counts.became_unreachable}
        </li>
        <li>
          Outbound became reachable:
          {analysis.summary.outbound_status_counts.became_reachable}
        </li>
        <li>
          Inbound became reachable:
          {analysis.summary.inbound_status_counts.became_reachable}
        </li>
      </ul>
    {/if}
  {/snippet}

  {#snippet main()}
    <MapEvents onclick={addGateway} />

    <GeoJSON data={neighbourhood}>
      <FillLayer
        {...layerId("gateway-analysis-cells")}
        filter={["==", ["get", "kind"], "cell"]}
        paint={{ "fill-color": colorByCellColor(), "fill-opacity": 0.35 }}
      />
    </GeoJSON>

    <GeoJSON data={neighbourhoodBoundary}>
      <FillLayer
        {...layerId("gateway-analysis-neighbourhood-highlight")}
        paint={{ "fill-color": "#168bd2", "fill-opacity": 0.24 }}
        interactive={false}
      />
      <LineLayer
        {...layerId("gateway-analysis-neighbourhood-boundary-halo")}
        paint={{ "line-color": "white", "line-width": 8 }}
        interactive={false}
      />
      <LineLayer
        {...layerId("gateway-analysis-neighbourhood-boundary")}
        paint={{ "line-color": "#124a73", "line-width": 4 }}
        interactive={false}
      />
    </GeoJSON>

    <GeoJSON data={roadFeatures}>
      <LineLayer
        {...layerId("gateway-analysis-base-roads")}
        paint={{ "line-color": "#9b9b9b", "line-width": 3 }}
        interactive={false}
      />
    </GeoJSON>

    {#if analysis}
      <GeoJSON data={resultRoads}>
        <LineLayer
          {...layerId("gateway-analysis-result-roads")}
          paint={{
            "line-color": [
              "case",
              ["==", ["get", "has_comparable_combined"], false],
              "#a6a6a6",
              [
                "interpolate",
                ["linear"],
                ["get", "combined_delta_time_s"],
                -absoluteMaxDelta,
                "#1a9641",
                0,
                "white",
                absoluteMaxDelta,
                "#d7191c",
              ],
            ],
            "line-width": 6,
          }}
          manageHoverState
        >
          <Popup openOn="hover">
            {#snippet children({ data })}
              {@const props = data!.properties!}
              <p>{props.segment_id}</p>
              <p>
                Combined additional time:
                {formatSigned(props.combined_delta_time_s, prettyPrintTime)}
              </p>
              <p>
                Combined additional distance:
                {formatSigned(
                  props.combined_delta_distance_m,
                  prettyPrintDistance,
                )}
              </p>
              <p>
                Comparable-route coverage:
                {props.combined_coverage == null
                  ? "Unavailable"
                  : `${Math.round(props.combined_coverage * 100)}%`}
              </p>
            {/snippet}
          </Popup>
        </LineLayer>
      </GeoJSON>
    {/if}

    {#each selectedGateways as gateway, index (`${gateway.road_id}:${gateway.percent_along}`)}
      <Marker lngLat={gateway.center}>
        <button
          class="gateway-marker"
          type="button"
          title="Remove gateway X{index + 1}"
          aria-label="Remove gateway X{index + 1}"
          onclick={(event) => {
            event.stopPropagation();
            removeGateway(index);
          }}
        >
          X{index + 1}
        </button>
      </Marker>
    {/each}

    {#if analysis}
      <GeoJSON data={labels}>
        <SymbolLayer
          {...layerId("gateway-analysis-labels")}
          layout={{
            "text-field": ["get", "label"],
            "text-size": 12,
            "text-anchor": "center",
            "text-allow-overlap": true,
            "text-ignore-placement": true,
          }}
          paint={{
            "text-color": "#222222",
            "text-halo-color": "white",
            "text-halo-width": 2,
          }}
        />
      </GeoJSON>
    {/if}

    <ModalFilterLayer interactive={false} />
  {/snippet}
</SplitComponent>

<style>
  .gateway-marker {
    display: flex;
    align-items: center;
    justify-content: center;
    min-width: 38px;
    height: 38px;
    padding: 0 7px;
    border: 2px solid white;
    border-radius: 20px;
    background: #e87900;
    color: white;
    font-weight: 700;
    box-shadow: 0 1px 5px #0008;
    cursor: pointer;
  }
</style>
