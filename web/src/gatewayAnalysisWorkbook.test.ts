import ExcelJS from "exceljs";
import { describe, expect, it } from "vitest";
import {
  createGatewayAnalysisWorkbook,
  type GatewayWorkbookMetadata,
} from "./gatewayAnalysisWorkbook";
import type { GatewayAnalysisResult } from "./wasm";

const unavailable: GatewayAnalysisResult["summary"]["outbound"] = {
  mean_delta_distance_m: null,
  mean_delta_time_s: null,
  comparable_pairs: 0,
  eligible_pairs: 1,
  pair_coverage: 0,
  length_weighted_coverage: 0,
};

const result: GatewayAnalysisResult = {
  segments: [
    {
      segment_id: "S1",
      segment_road: 7,
      center: [-1.25, 52.75],
      length_m: 120,
      outbound: unavailable,
      inbound: {
        mean_delta_distance_m: -40,
        mean_delta_time_s: -12,
        comparable_pairs: 1,
        eligible_pairs: 1,
        pair_coverage: 1,
        length_weighted_coverage: 1,
      },
      combined: unavailable,
    },
  ],
  gateways: [
    {
      gateway_id: "X1",
      gateway_road: 9,
      center: [-1.2, 52.8],
      outbound: unavailable,
      inbound: {
        mean_delta_distance_m: -40,
        mean_delta_time_s: -12,
        comparable_pairs: 1,
        eligible_pairs: 1,
        pair_coverage: 1,
        length_weighted_coverage: 1,
      },
      combined: unavailable,
    },
  ],
  pairs: [
    {
      segment_id: "S1",
      segment_road: 7,
      gateway_id: "X1",
      gateway_road: 9,
      segment_length_m: 120,
      outbound: {
        status: "became_unreachable",
        baseline: { distance_m: 900, time_s: 180 },
        comparison: null,
        delta_distance_m: null,
        delta_time_s: null,
      },
      inbound: {
        status: "comparable",
        baseline: { distance_m: 940, time_s: 190 },
        comparison: { distance_m: 900, time_s: 178 },
        delta_distance_m: -40,
        delta_time_s: -12,
      },
      combined_delta_distance_m: null,
      combined_delta_time_s: null,
    },
  ],
  summary: {
    outbound: unavailable,
    inbound: {
      mean_delta_distance_m: -40,
      mean_delta_time_s: -12,
      comparable_pairs: 1,
      eligible_pairs: 1,
      pair_coverage: 1,
      length_weighted_coverage: 1,
    },
    combined: unavailable,
    outbound_status_counts: {
      comparable: 0,
      became_unreachable: 1,
      became_reachable: 0,
      unreachable_in_both: 0,
    },
    inbound_status_counts: {
      comparable: 1,
      became_unreachable: 0,
      became_reachable: 0,
      unreachable_in_both: 0,
    },
  },
};

const metadata: GatewayWorkbookMetadata = {
  neighbourhoodName: "Test neighbourhood",
  baselineName: "Original OSM baseline",
  comparisonName: "Plan A",
};

describe("createGatewayAnalysisWorkbook", () => {
  it("exports stable pair identifiers, signed values, unavailable routes, and summaries", async () => {
    const workbook = createGatewayAnalysisWorkbook(result, metadata);
    const detail = workbook.getWorksheet("Segment-Gateway Detail");
    const summary = workbook.getWorksheet("Neighborhood Summary");

    expect(detail).toBeDefined();
    expect(summary).toBeDefined();
    expect(detail!.rowCount).toBe(2);
    const headers = detail!.getRow(1).values as string[];
    const cells = detail!.getRow(2);
    const cell = (header: string) =>
      cells.getCell(headers.indexOf(header)).value;

    expect(cell("Segment ID")).toBe("S1");
    expect(cell("Gateway ID")).toBe("X1");
    expect(cell("Outbound status")).toBe("Became unreachable");
    expect(cell("Outbound baseline distance (m)")).toBe(900);
    expect(cell("Outbound comparison distance (m)")).toBeNull();
    expect(cell("Outbound delta time (s)")).toBeNull();
    expect(cell("Inbound delta time (s)")).toBe(-12);
    expect(cell("Combined status")).toBe("Not comparable in both directions");
    expect(cell("Combined delta time (s)")).toBeNull();
    expect(cell("Segment outbound mean delta time (s)")).toBe("Unavailable");
    expect(
      cells.getCell(headers.indexOf("Gateway combined coverage")).numFmt,
    ).toBe("0.0%");

    const summaryText = summary!.getSheetValues().flat().join(" ");
    expect(summaryText).toContain(metadata.baselineName);
    expect(summaryText).toContain(metadata.comparisonName);
    expect(summaryText).toContain("not trip volume");
    const outboundMeanTime = Array.from(
      { length: summary!.rowCount },
      (_, index) => summary!.getRow(index + 1),
    ).find((row) => row.getCell(1).value == "Mean delta time (s)");
    expect(outboundMeanTime?.getCell(2).value).toBe("Unavailable");
    const bytes = await workbook.xlsx.writeBuffer();
    expect(bytes.byteLength).toBeGreaterThan(0);

    const reopened = new ExcelJS.Workbook();
    await reopened.xlsx.load(bytes);
    expect(reopened.worksheets.map((sheet) => sheet.name)).toEqual([
      "Segment-Gateway Detail",
      "Neighborhood Summary",
    ]);
    expect(
      reopened
        .getWorksheet("Segment-Gateway Detail")!
        .getRow(2)
        .getCell(headers.indexOf("Gateway ID")).value,
    ).toBe("X1");
  });
});
