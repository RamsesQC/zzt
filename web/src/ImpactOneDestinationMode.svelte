<script lang="ts">
  import type { Feature } from "geojson";
  import {
    LngLat,
    type MapGeoJSONFeature,
    type MapMouseEvent,
  } from "maplibre-gl";
  import { onMount, tick } from "svelte";
  import {
    FillLayer,
    GeoJSON,
    LineLayer,
    MapEvents,
    Popup,
  } from "svelte-maplibre";
  import { constructMatchExpression, emptyGeojson } from "svelte-utils/map";
  import { SplitComponent } from "svelte-utils/top_bar_layout";
  import BackButton from "./BackButton.svelte";
  import {
    DotMarker,
    layerId,
    ModeLink,
    pageTitle,
    prettyPrintDistance,
    prettyPrintTime,
  } from "./common";
  import CompareConfigurationSelector from "./common/CompareConfigurationSelector.svelte";
  import { setImpactRouteLayerOrder } from "./common/zorder";
  import { colorByCellColor, ModalFilterLayer } from "./layers";
  import {
    backend,
    ensurePointInVisibleBounds,
    map,
    mode,
    mutationCounter,
    oneDestination,
  } from "./stores";
  import type { CompareRoute, ImpactDirection } from "./wasm";

  let neighbourhoodGj = $backend!.renderNeighbourhood();

  type RouteDirection = "outbound" | "inbound";
  type ImpactMode = "directional" | "both";

  let hovered: (Feature & MapGeoJSONFeature) | undefined = $state();
  let impactMode = $state<ImpactMode>("directional");
  let directionalDirection = $state<RouteDirection>("outbound");
  let topDirection = $state<RouteDirection>("outbound");
  let impactDirection = $derived<ImpactDirection>(
    impactMode == "both" ? "both" : directionalDirection,
  );

  onMount(() => {
    // There seems to be a race with the Marker component, so we wait just a bit before updating.
    setTimeout(() => {
      if ($oneDestination) {
        ensurePointInVisibleBounds(oneDestination);
      }
    }, 10);
  });

  function previewRoutes(
    hovered: Feature | undefined,
    direction: "outbound" | "inbound",
  ): CompareRoute {
    if (!hovered) {
      return emptyGeojson() as CompareRoute;
    }
    const roadPoint = new LngLat(
      hovered.properties!.pt1_x,
      hovered.properties!.pt1_y,
    );
    const routes =
      direction == "inbound"
        ? $backend!.compareRoute($oneDestination, roadPoint, 1.0)
        : $backend!.compareRoute(roadPoint, $oneDestination, 1.0);
    return hasCompleteComparison(routes)
      ? routes
      : (emptyGeojson() as CompareRoute);
  }

  function hasCompleteComparison(routes: CompareRoute): boolean {
    return (
      routes.features.some((f) => f.properties.kind == "before") &&
      routes.features.some((f) => f.properties.kind == "after")
    );
  }

  function prettyPrintSignedValue(
    delta: number,
    format: (value: number) => string,
  ): string {
    if (delta > 0) {
      return `+${format(delta)}`;
    }
    if (delta < 0) {
      return `-${format(-delta)}`;
    }
    return format(0);
  }

  function prettyPrintDelta(
    after: number,
    before: number,
    format: (value: number) => string,
  ): string {
    return prettyPrintSignedValue(after - before, format);
  }

  function prettyPrintAverageDelta(
    outboundAfter: number,
    outboundBefore: number,
    inboundAfter: number,
    inboundBefore: number,
    format: (value: number) => string,
  ): string {
    const averageDelta =
      (outboundAfter - outboundBefore + inboundAfter - inboundBefore) / 2;
    return prettyPrintSignedValue(averageDelta, format);
  }

  function routeLineColor(direction: "outbound" | "inbound") {
    if (direction == "inbound") {
      return constructMatchExpression(
        ["get", "kind"],
        { before: "#ff9800", after: "green" },
        "#ff9800",
      );
    }
    return constructMatchExpression(
      ["get", "kind"],
      { before: "red", after: "blue" },
      "red",
    );
  }

  function onKeyDown(e: KeyboardEvent) {
    const target = e.target;
    if (
      e.key.toLowerCase() != "r" ||
      e.repeat ||
      e.ctrlKey ||
      e.metaKey ||
      e.altKey ||
      target instanceof HTMLInputElement ||
      target instanceof HTMLSelectElement ||
      target instanceof HTMLTextAreaElement ||
      (target instanceof HTMLElement && target.isContentEditable)
    ) {
      return;
    }

    e.preventDefault();
    if (impactMode == "both") {
      topDirection = topDirection == "outbound" ? "inbound" : "outbound";
    } else {
      directionalDirection =
        directionalDirection == "outbound" ? "inbound" : "outbound";
    }
  }

  $effect(() => {
    $map;
    if (impactMode == "both") {
      topDirection;
      tick().then(() => {
        if (impactMode == "both") {
          setImpactRouteLayerOrder(topDirection);
        }
      });
    }
  });

  function onRightClick(e: MapMouseEvent) {
    // Move the first marker, for convenience
    $oneDestination = e.lngLat;
  }
  let perRoadGj = $derived.by(() => {
    $mutationCounter;
    return $backend!.impactToOneDestination($oneDestination, impactDirection);
  });
  let displayedRoadsGj = $derived.by(() => {
    if (impactMode == "both") {
      return perRoadGj;
    }
    return {
      ...perRoadGj,
      features: perRoadGj.features.filter(
        (f) => typeof f.properties.time_ratio == "number",
      ),
    };
  });
  let outboundRouteGj = $derived.by(() => {
    $mutationCounter;
    return impactMode == "directional" && directionalDirection == "inbound"
      ? (emptyGeojson() as CompareRoute)
      : previewRoutes(hovered, "outbound");
  });
  let inboundRouteGj = $derived.by(() => {
    $mutationCounter;
    return impactMode == "directional" && directionalDirection == "outbound"
      ? (emptyGeojson() as CompareRoute)
      : previewRoutes(hovered, "inbound");
  });
  let activeRouteGj = $derived(
    directionalDirection == "inbound" ? inboundRouteGj : outboundRouteGj,
  );
  let routeBefore = $derived(
    activeRouteGj.features.find((f) => f.properties.kind == "before"),
  );
  let routeAfter = $derived(
    activeRouteGj.features.find((f) => f.properties.kind == "after"),
  );
  let outboundBefore = $derived(
    outboundRouteGj.features.find((f) => f.properties.kind == "before"),
  );
  let outboundAfter = $derived(
    outboundRouteGj.features.find((f) => f.properties.kind == "after"),
  );
  let inboundBefore = $derived(
    inboundRouteGj.features.find((f) => f.properties.kind == "before"),
  );
  let inboundAfter = $derived(
    inboundRouteGj.features.find((f) => f.properties.kind == "after"),
  );
</script>

<svelte:window onkeydown={onKeyDown} />
<MapEvents oncontextmenu={onRightClick} />

<SplitComponent>
  {#snippet top()}
    <nav aria-label="breadcrumb">
      <ul>
        <li>
          <ModeLink mode={{ mode: "title" }} />
        </li>
        <li>
          <ModeLink mode={{ mode: "pick-neighbourhood" }} />
        </li>
        <li>
          <ModeLink mode={{ mode: "neighbourhood" }} />
        </li>
        <li>{pageTitle($mode.mode)}</li>
      </ul>
    </nav>
  {/snippet}

  {#snippet left()}
    <BackButton mode={{ mode: "neighbourhood" }} />

    {#if impactMode == "both"}
      <p>
        This shows both directions. The map uses the mean of the outbound and
        inbound time ratios.
      </p>
    {:else if directionalDirection == "inbound"}
      <p>
        This shows the change in driving time from the destination to each road
        in the neighbourhood.
      </p>
    {:else}
      <p>
        This shows the change in driving time from each road in the
        neighbourhood to the destination.
      </p>
    {/if}
    <p>
      {#if impactMode == "both"}
        Press <kbd>R</kbd> to switch which direction is drawn on top.
      {:else}
        Press <kbd>R</kbd> to toggle Outbound/Inbound.
      {/if}
      Drag the pin to move the destination.
    </p>
    <label>
      Mode
      <select bind:value={impactMode}>
        <option value="directional">Outbound / Inbound</option>
        <option value="both">Both</option>
      </select>
    </label>
    <CompareConfigurationSelector />

    {#if impactMode == "both"}
      {#if !hovered}
        <p>Hover on a road to compare both directions.</p>
      {/if}
      <h3>
        Outbound (before: red, after: blue)
        {#if topDirection == "outbound"}- on top{/if}
      </h3>
      {#if hovered && hasCompleteComparison(outboundRouteGj)}
        <u style:color="red">Route in comparison configuration</u>
        <p>
          {prettyPrintDistance(outboundBefore!.properties.distance)},
          {prettyPrintTime(outboundBefore!.properties.time)}
        </p>
        <u style:color="blue">Route in active configuration</u>
        <p>
          {prettyPrintDistance(outboundAfter!.properties.distance)},
          {prettyPrintTime(outboundAfter!.properties.time)}
        </p>
        <p>
          Change (after - before):
          {prettyPrintDelta(
            outboundAfter!.properties.distance,
            outboundBefore!.properties.distance,
            prettyPrintDistance,
          )} distance,
          {prettyPrintDelta(
            outboundAfter!.properties.time,
            outboundBefore!.properties.time,
            prettyPrintTime,
          )} time
        </p>
      {:else if hovered}
        <p>No complete outbound route comparison is available.</p>
      {/if}

      <h3>
        Inbound (before: orange, after: green)
        {#if topDirection == "inbound"}- on top{/if}
      </h3>
      {#if hovered && hasCompleteComparison(inboundRouteGj)}
        <u style:color="#ff9800">Route in comparison configuration</u>
        <p>
          {prettyPrintDistance(inboundBefore!.properties.distance)},
          {prettyPrintTime(inboundBefore!.properties.time)}
        </p>
        <u style:color="green">Route in active configuration</u>
        <p>
          {prettyPrintDistance(inboundAfter!.properties.distance)},
          {prettyPrintTime(inboundAfter!.properties.time)}
        </p>
        <p>
          Change (after - before):
          {prettyPrintDelta(
            inboundAfter!.properties.distance,
            inboundBefore!.properties.distance,
            prettyPrintDistance,
          )} distance,
          {prettyPrintDelta(
            inboundAfter!.properties.time,
            inboundBefore!.properties.time,
            prettyPrintTime,
          )} time
        </p>
      {:else if hovered}
        <p>No complete inbound route comparison is available.</p>
      {/if}
      {#if hovered && hasCompleteComparison(outboundRouteGj) && hasCompleteComparison(inboundRouteGj)}
        <p>
          Average change (after - before):
          {prettyPrintAverageDelta(
            outboundAfter!.properties.distance,
            outboundBefore!.properties.distance,
            inboundAfter!.properties.distance,
            inboundBefore!.properties.distance,
            prettyPrintDistance,
          )} distance,
          {prettyPrintAverageDelta(
            outboundAfter!.properties.time,
            outboundBefore!.properties.time,
            inboundAfter!.properties.time,
            inboundBefore!.properties.time,
            prettyPrintTime,
          )} time
        </p>
      {:else if hovered}
        <p>Average change (after - before): Unavailable</p>
      {/if}
    {:else}
      <u style:color={impactDirection == "inbound" ? "#ff9800" : "red"}
        >Route in comparison configuration</u
      >
      {#if routeBefore}
        <p>
          {prettyPrintDistance(routeBefore.properties.distance)},
          {prettyPrintTime(routeBefore.properties.time)}
        </p>
      {:else if routeAfter}
        <p>
          No possible route (
          <i>This is usually a known software bug</i>
          )
        </p>
      {:else}
        <p>Hover on a road to compare</p>
      {/if}

      <u style:color={impactDirection == "inbound" ? "green" : "blue"}
        >Route in active configuration</u
      >
      {#if routeAfter}
        <p>
          {prettyPrintDistance(routeAfter.properties.distance)},
          {prettyPrintTime(routeAfter.properties.time)}
        </p>
      {:else if routeBefore}
        <p>
          No possible route (
          <i>This is usually a known software bug</i>
          )
        </p>
      {:else}
        <p>Hover on a road to compare</p>
      {/if}
      {#if routeBefore && routeAfter}
        <p>
          Change (after - before):
          {prettyPrintDelta(
            routeAfter.properties.distance,
            routeBefore.properties.distance,
            prettyPrintDistance,
          )} distance,
          {prettyPrintDelta(
            routeAfter.properties.time,
            routeBefore.properties.time,
            prettyPrintTime,
          )} time
        </p>
      {/if}
    {/if}
  {/snippet}

  {#snippet main()}
    <GeoJSON data={neighbourhoodGj} generateId>
      <FillLayer
        {...layerId("cells")}
        filter={["==", ["get", "kind"], "cell"]}
        paint={{
          "fill-color": colorByCellColor(),
          "fill-opacity": 0.6,
        }}
      />
    </GeoJSON>

    <GeoJSON data={displayedRoadsGj} generateId>
      <LineLayer
        {...layerId("interior-roads")}
        paint={{
          "line-color": [
            "case",
            ["has", "time_ratio"],
            [
              "interpolate-hcl",
              ["linear"],
              ["get", "time_ratio"],
              1,
              "white",
              Math.max(perRoadGj.highest_time_ratio, 1.1),
              "red",
            ],
            "#a6a6a6",
          ],
          "line-width": 5,
        }}
        manageHoverState
        bind:hovered
      >
        <Popup openOn="hover">
          {#snippet children({ data })}
            {@const props = data!.properties!}
            {#if impactDirection == "both"}
              <p>
                Outbound time ratio: {props.outbound_available
                  ? (props.outbound_time_ratio?.toFixed(1) ?? "Unavailable")
                  : "Unavailable"}
              </p>
              <p>
                Inbound time ratio: {props.inbound_available
                  ? (props.inbound_time_ratio?.toFixed(1) ?? "Unavailable")
                  : "Unavailable"}
              </p>
            {:else}
              <p>Time ratio: {props.time_ratio?.toFixed(1) ?? "Unavailable"}</p>
            {/if}
          {/snippet}
        </Popup>
      </LineLayer>
    </GeoJSON>

    {#if impactMode == "both" || directionalDirection == "outbound"}
      <GeoJSON data={outboundRouteGj}>
        <LineLayer
          {...layerId("impact-route-outbound")}
          interactive={false}
          paint={{ "line-width": 10, "line-color": routeLineColor("outbound") }}
        />
      </GeoJSON>
    {/if}
    {#if impactMode == "both" || directionalDirection == "inbound"}
      <GeoJSON data={inboundRouteGj}>
        <LineLayer
          {...layerId("impact-route-inbound")}
          interactive={false}
          paint={{ "line-width": 10, "line-color": routeLineColor("inbound") }}
        />
      </GeoJSON>
    {/if}

    <ModalFilterLayer interactive={false} />

    <DotMarker bind:lngLat={$oneDestination} draggable>X</DotMarker>
  {/snippet}
</SplitComponent>
