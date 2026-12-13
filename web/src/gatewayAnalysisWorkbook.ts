import ExcelJS from "exceljs";
import type {
  GatewayAggregate,
  GatewayAnalysisResult,
  GatewayDirectionComparison,
  GatewayRouteStatus,
} from "./wasm";

export interface GatewayWorkbookMetadata {
  neighbourhoodName: string;
  baselineName: string;
  comparisonName: string;
}

interface DetailColumn {
  header: string;
  key: string;
  width: number;
}

const detailColumns: DetailColumn[] = [
  { header: "Segment ID", key: "segment_id", width: 13 },
  { header: "Gateway ID", key: "gateway_id", width: 13 },
  { header: "Segment length (m)", key: "segment_length_m", width: 19 },
  { header: "Segment midpoint longitude", key: "segment_longitude", width: 25 },
  { header: "Segment midpoint latitude", key: "segment_latitude", width: 23 },
  { header: "Gateway longitude", key: "gateway_longitude", width: 19 },
  { header: "Gateway latitude", key: "gateway_latitude", width: 17 },
  { header: "Outbound status", key: "outbound_status", width: 22 },
  {
    header: "Outbound baseline distance (m)",
    key: "outbound_baseline_distance_m",
    width: 30,
  },
  {
    header: "Outbound comparison distance (m)",
    key: "outbound_comparison_distance_m",
    width: 32,
  },
  {
    header: "Outbound delta distance (m)",
    key: "outbound_delta_distance_m",
    width: 27,
  },
  {
    header: "Outbound baseline time (s)",
    key: "outbound_baseline_time_s",
    width: 27,
  },
  {
    header: "Outbound comparison time (s)",
    key: "outbound_comparison_time_s",
    width: 29,
  },
  {
    header: "Outbound delta time (s)",
    key: "outbound_delta_time_s",
    width: 24,
  },
  { header: "Inbound status", key: "inbound_status", width: 22 },
  {
    header: "Inbound baseline distance (m)",
    key: "inbound_baseline_distance_m",
    width: 29,
  },
  {
    header: "Inbound comparison distance (m)",
    key: "inbound_comparison_distance_m",
    width: 31,
  },
  {
    header: "Inbound delta distance (m)",
    key: "inbound_delta_distance_m",
    width: 26,
  },
  {
    header: "Inbound baseline time (s)",
    key: "inbound_baseline_time_s",
    width: 26,
  },
  {
    header: "Inbound comparison time (s)",
    key: "inbound_comparison_time_s",
    width: 28,
  },
  {
    header: "Inbound delta time (s)",
    key: "inbound_delta_time_s",
    width: 23,
  },
  { header: "Combined status", key: "combined_status", width: 42 },
  {
    header: "Combined delta distance (m)",
    key: "combined_delta_distance_m",
    width: 27,
  },
  {
    header: "Combined delta time (s)",
    key: "combined_delta_time_s",
    width: 24,
  },
  {
    header: "Segment outbound mean delta distance (m)",
    key: "segment_outbound_mean_delta_distance_m",
    width: 39,
  },
  {
    header: "Segment outbound mean delta time (s)",
    key: "segment_outbound_mean_delta_time_s",
    width: 36,
  },
  {
    header: "Segment inbound mean delta distance (m)",
    key: "segment_inbound_mean_delta_distance_m",
    width: 38,
  },
  {
    header: "Segment inbound mean delta time (s)",
    key: "segment_inbound_mean_delta_time_s",
    width: 35,
  },
  {
    header: "Segment combined mean delta distance (m)",
    key: "segment_combined_mean_delta_distance_m",
    width: 40,
  },
  {
    header: "Segment combined mean delta time (s)",
    key: "segment_combined_mean_delta_time_s",
    width: 36,
  },
  {
    header: "Segment outbound coverage",
    key: "segment_outbound_coverage",
    width: 27,
  },
  {
    header: "Segment inbound coverage",
    key: "segment_inbound_coverage",
    width: 26,
  },
  {
    header: "Segment combined coverage",
    key: "segment_combined_coverage",
    width: 27,
  },
  {
    header: "Gateway outbound mean delta distance (m)",
    key: "gateway_outbound_mean_delta_distance_m",
    width: 39,
  },
  {
    header: "Gateway outbound mean delta time (s)",
    key: "gateway_outbound_mean_delta_time_s",
    width: 36,
  },
  {
    header: "Gateway inbound mean delta distance (m)",
    key: "gateway_inbound_mean_delta_distance_m",
    width: 38,
  },
  {
    header: "Gateway inbound mean delta time (s)",
    key: "gateway_inbound_mean_delta_time_s",
    width: 35,
  },
  {
    header: "Gateway combined mean delta distance (m)",
    key: "gateway_combined_mean_delta_distance_m",
    width: 40,
  },
  {
    header: "Gateway combined mean delta time (s)",
    key: "gateway_combined_mean_delta_time_s",
    width: 36,
  },
  {
    header: "Gateway outbound coverage",
    key: "gateway_outbound_coverage",
    width: 27,
  },
  {
    header: "Gateway inbound coverage",
    key: "gateway_inbound_coverage",
    width: 26,
  },
  {
    header: "Gateway combined coverage",
    key: "gateway_combined_coverage",
    width: 27,
  },
];

const statusNames: Record<GatewayRouteStatus, string> = {
  comparable: "Comparable",
  became_unreachable: "Became unreachable",
  became_reachable: "Became reachable",
  unreachable_in_both: "Unreachable in both",
};

function nullableMetric(value: number | null): number | null {
  return value == null || !Number.isFinite(value) ? null : value;
}

function aggregateValue(value: number | null): number | string {
  return value == null || !Number.isFinite(value) ? "Unavailable" : value;
}

function comparisonCells(comparison: GatewayDirectionComparison) {
  return {
    status: statusNames[comparison.status],
    baseline_distance_m: comparison.baseline?.distance_m ?? null,
    comparison_distance_m: comparison.comparison?.distance_m ?? null,
    delta_distance_m: nullableMetric(comparison.delta_distance_m),
    baseline_time_s: comparison.baseline?.time_s ?? null,
    comparison_time_s: comparison.comparison?.time_s ?? null,
    delta_time_s: nullableMetric(comparison.delta_time_s),
  };
}

function styleHeader(row: ExcelJS.Row) {
  row.height = 32;
  row.eachCell((cell) => {
    cell.font = { bold: true, color: { argb: "FFFFFFFF" } };
    cell.fill = {
      type: "pattern",
      pattern: "solid",
      fgColor: { argb: "FF155B87" },
    };
    cell.alignment = { vertical: "middle", wrapText: true };
  });
}

function addAggregateRows(
  worksheet: ExcelJS.Worksheet,
  summary: GatewayAnalysisResult["summary"],
) {
  worksheet.addRow([
    "Neighborhood averages (signed comparison - baseline deltas)",
    "Outbound",
    "Inbound",
    "Combined",
  ]);
  styleHeader(worksheet.lastRow!);

  const aggregateColumns: [string, keyof GatewayAggregate][] = [
    ["Mean delta distance (m)", "mean_delta_distance_m"],
    ["Mean delta time (s)", "mean_delta_time_s"],
    ["Comparable pairs", "comparable_pairs"],
    ["Eligible pairs", "eligible_pairs"],
    ["Pair-count coverage", "pair_coverage"],
    ["Length-weighted coverage", "length_weighted_coverage"],
  ];

  for (const [label, key] of aggregateColumns) {
    const row = worksheet.addRow([
      label,
      aggregateValue(summary.outbound[key]),
      aggregateValue(summary.inbound[key]),
      aggregateValue(summary.combined[key]),
    ]);
    if (key == "pair_coverage" || key == "length_weighted_coverage") {
      for (let column = 2; column <= 4; column++) {
        row.getCell(column).numFmt = "0.0%";
      }
    } else if (key == "mean_delta_distance_m" || key == "mean_delta_time_s") {
      for (let column = 2; column <= 4; column++) {
        row.getCell(column).numFmt = "#,##0.0;[Red]-#,##0.0";
      }
    }
  }
}

export function createGatewayAnalysisWorkbook(
  result: GatewayAnalysisResult,
  metadata: GatewayWorkbookMetadata,
): ExcelJS.Workbook {
  const workbook = new ExcelJS.Workbook();
  workbook.creator = "Average Additional Time Analysis";
  workbook.created = new Date();

  const segmentById = new Map(
    result.segments.map((segment) => [segment.segment_id, segment]),
  );
  const gatewayById = new Map(
    result.gateways.map((gateway) => [gateway.gateway_id, gateway]),
  );
  const detail = workbook.addWorksheet("Segment-Gateway Detail", {
    views: [{ state: "frozen", ySplit: 1, xSplit: 2 }],
  });
  detail.columns = detailColumns;

  for (const pair of result.pairs) {
    const segment = segmentById.get(pair.segment_id);
    const gateway = gatewayById.get(pair.gateway_id);
    if (!segment || !gateway) {
      throw new Error(
        `Missing summary data for ${pair.segment_id}/${pair.gateway_id}`,
      );
    }
    const outbound = comparisonCells(pair.outbound);
    const inbound = comparisonCells(pair.inbound);
    detail.addRow({
      segment_id: pair.segment_id,
      gateway_id: pair.gateway_id,
      segment_length_m: pair.segment_length_m,
      segment_longitude: segment.center[0],
      segment_latitude: segment.center[1],
      gateway_longitude: gateway.center[0],
      gateway_latitude: gateway.center[1],
      outbound_status: outbound.status,
      outbound_baseline_distance_m: outbound.baseline_distance_m,
      outbound_comparison_distance_m: outbound.comparison_distance_m,
      outbound_delta_distance_m: outbound.delta_distance_m,
      outbound_baseline_time_s: outbound.baseline_time_s,
      outbound_comparison_time_s: outbound.comparison_time_s,
      outbound_delta_time_s: outbound.delta_time_s,
      inbound_status: inbound.status,
      inbound_baseline_distance_m: inbound.baseline_distance_m,
      inbound_comparison_distance_m: inbound.comparison_distance_m,
      inbound_delta_distance_m: inbound.delta_distance_m,
      inbound_baseline_time_s: inbound.baseline_time_s,
      inbound_comparison_time_s: inbound.comparison_time_s,
      inbound_delta_time_s: inbound.delta_time_s,
      combined_status:
        pair.combined_delta_time_s == null
          ? "Not comparable in both directions"
          : "Comparable",
      combined_delta_distance_m: nullableMetric(pair.combined_delta_distance_m),
      combined_delta_time_s: nullableMetric(pair.combined_delta_time_s),
      segment_combined_mean_delta_distance_m: aggregateValue(
        segment.combined.mean_delta_distance_m,
      ),
      segment_combined_mean_delta_time_s: aggregateValue(
        segment.combined.mean_delta_time_s,
      ),
      segment_outbound_mean_delta_distance_m: aggregateValue(
        segment.outbound.mean_delta_distance_m,
      ),
      segment_outbound_mean_delta_time_s: aggregateValue(
        segment.outbound.mean_delta_time_s,
      ),
      segment_inbound_mean_delta_distance_m: aggregateValue(
        segment.inbound.mean_delta_distance_m,
      ),
      segment_inbound_mean_delta_time_s: aggregateValue(
        segment.inbound.mean_delta_time_s,
      ),
      segment_outbound_coverage: segment.outbound.length_weighted_coverage,
      segment_inbound_coverage: segment.inbound.length_weighted_coverage,
      segment_combined_coverage: segment.combined.length_weighted_coverage,
      gateway_outbound_mean_delta_distance_m: aggregateValue(
        gateway.outbound.mean_delta_distance_m,
      ),
      gateway_outbound_mean_delta_time_s: aggregateValue(
        gateway.outbound.mean_delta_time_s,
      ),
      gateway_inbound_mean_delta_distance_m: aggregateValue(
        gateway.inbound.mean_delta_distance_m,
      ),
      gateway_inbound_mean_delta_time_s: aggregateValue(
        gateway.inbound.mean_delta_time_s,
      ),
      gateway_combined_mean_delta_distance_m: aggregateValue(
        gateway.combined.mean_delta_distance_m,
      ),
      gateway_combined_mean_delta_time_s: aggregateValue(
        gateway.combined.mean_delta_time_s,
      ),
      gateway_outbound_coverage: gateway.outbound.length_weighted_coverage,
      gateway_inbound_coverage: gateway.inbound.length_weighted_coverage,
      gateway_combined_coverage: gateway.combined.length_weighted_coverage,
    });
  }

  detail.getColumn("segment_length_m").numFmt = "#,##0.0";
  for (const key of [
    "segment_longitude",
    "segment_latitude",
    "gateway_longitude",
    "gateway_latitude",
  ]) {
    detail.getColumn(key).numFmt = "0.0000000";
  }
  for (const key of [
    "outbound_baseline_distance_m",
    "outbound_comparison_distance_m",
    "outbound_delta_distance_m",
    "outbound_baseline_time_s",
    "outbound_comparison_time_s",
    "outbound_delta_time_s",
    "inbound_baseline_distance_m",
    "inbound_comparison_distance_m",
    "inbound_delta_distance_m",
    "inbound_baseline_time_s",
    "inbound_comparison_time_s",
    "inbound_delta_time_s",
    "combined_delta_distance_m",
    "combined_delta_time_s",
    "segment_outbound_mean_delta_distance_m",
    "segment_outbound_mean_delta_time_s",
    "segment_inbound_mean_delta_distance_m",
    "segment_inbound_mean_delta_time_s",
    "segment_combined_mean_delta_distance_m",
    "segment_combined_mean_delta_time_s",
    "gateway_outbound_mean_delta_distance_m",
    "gateway_outbound_mean_delta_time_s",
    "gateway_inbound_mean_delta_distance_m",
    "gateway_inbound_mean_delta_time_s",
    "gateway_combined_mean_delta_distance_m",
    "gateway_combined_mean_delta_time_s",
  ]) {
    detail.getColumn(key).numFmt = "#,##0.0;[Red]-#,##0.0";
  }
  for (const key of [
    "segment_outbound_coverage",
    "segment_inbound_coverage",
    "segment_combined_coverage",
    "gateway_outbound_coverage",
    "gateway_inbound_coverage",
    "gateway_combined_coverage",
  ]) {
    detail.getColumn(key).numFmt = "0.0%";
  }
  styleHeader(detail.getRow(1));
  detail.autoFilter = `A1:${detail.getColumn(detailColumns.length).letter}${detail.rowCount}`;
  detail.views = [{ state: "frozen", ySplit: 1, xSplit: 2 }];

  const summary = workbook.addWorksheet("Neighborhood Summary");
  summary.columns = [
    { width: 42 },
    { width: 34 },
    { width: 34 },
    { width: 34 },
    { width: 25 },
  ];
  summary.addRow(["Neighborhood gateway analysis"]);
  summary.mergeCells("A1:D1");
  summary.getCell("A1").font = {
    bold: true,
    size: 16,
    color: { argb: "FF155B87" },
  };
  summary.addRow(["Neighborhood", metadata.neighbourhoodName]);
  summary.addRow(["Baseline / before", metadata.baselineName]);
  summary.addRow(["Comparison / after", metadata.comparisonName]);
  summary.addRow(["Generated", new Date()]);
  summary.getCell("B5").numFmt = "yyyy-mm-dd hh:mm";
  summary.addRow(["Street segments", result.segments.length]);
  summary.addRow(["Selected gateways", result.gateways.length]);
  summary.addRow(["Segment-gateway pairs", result.pairs.length]);
  summary.addRow([]);
  addAggregateRows(summary, result.summary);

  const outboundStatuses = result.summary.outbound_status_counts;
  const inboundStatuses = result.summary.inbound_status_counts;
  summary.addRow([]);
  summary.addRow([
    "Route status counts",
    "Comparable",
    "Became unreachable",
    "Became reachable",
    "Unreachable in both",
  ]);
  styleHeader(summary.lastRow!);
  summary.addRow([
    "Outbound",
    outboundStatuses.comparable,
    outboundStatuses.became_unreachable,
    outboundStatuses.became_reachable,
    outboundStatuses.unreachable_in_both,
  ]);
  summary.addRow([
    "Inbound",
    inboundStatuses.comparable,
    inboundStatuses.became_unreachable,
    inboundStatuses.became_reachable,
    inboundStatuses.unreachable_in_both,
  ]);

  summary.addRow([]);
  summary.addRow(["Definitions and notes"]);
  styleHeader(summary.lastRow!);
  const notes = [
    [
      "Outbound",
      "Neighborhood street segment to gateway (leaving the neighborhood).",
    ],
    [
      "Inbound",
      "Gateway to neighborhood street segment (entering the neighborhood).",
    ],
    [
      "Signed deltas",
      "Comparison / after minus baseline / before. Negative values are improvements.",
    ],
    [
      "Length-weighted coverage",
      "Sum of segment lengths for comparable segment-gateway pairs divided by the sum for all eligible pairs. Combined coverage requires both directions to be comparable.",
    ],
    [
      "Length-weighting caveat",
      "Segment length is not trip volume, population, or census-demand weighting.",
    ],
    [
      "Missing routes",
      "Unavailable routes are not assigned a penalty. Statuses and coverage report missing comparisons.",
    ],
    [
      "Workbook layout",
      "Ambiguous template P/Q mean-distance/time columns are omitted. AD/AE 'Access index' headings are represented as combined length-weighted mean deltas instead.",
    ],
    [
      "Calculations",
      "All workbook values are calculated by the backend. No spreadsheet formulas recalculate the analysis.",
    ],
  ];
  for (const [label, text] of notes) {
    const row = summary.addRow([label, text]);
    row.height = 42;
  }
  summary.getColumn(2).width = 95;
  summary.getColumn(2).alignment = { wrapText: true, vertical: "top" };
  summary.getColumn(1).font = { bold: true };

  return workbook;
}
