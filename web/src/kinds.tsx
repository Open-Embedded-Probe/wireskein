// The panels one of which is enough, each one's content by its kind (a wave view, a list and a terminal are many).

import type { Component } from 'solid-js';
import * as A from './auto';
import { DetailPanel } from './detail';
import * as P from './panels';
import type { Kind } from './screen';
import { BusTablePanel, ChanTablePanel } from './tables';
import * as T from './tools';

export type Single = Exclude<Kind, 'wave' | 'list' | 'terminal'>;
export const PANELS: Record<Single, Component> = {
  summary: P.SummaryPanel, measure: P.MeasurePanel, markers: P.MarkersPanel, channels: ChanTablePanel, claims: BusTablePanel,
  search: P.SearchPanel, jobs: P.JobsPanel, info: P.RecordingPanel, decode: P.DecodePanel, keys: P.KeysPanel,
  capture: P.CapturePanel, run: P.RunPanel, compare: P.ComparePanel, perf: P.PerfPanel,
  stats: T.StatsPanel, periods: T.PeriodsPanel, pattern: T.PatternPanel, delays: T.DelaysPanel, spectrum: T.SpectrumPanel, xy: T.XyPanel, persist: T.PersistPanel,
  auto: A.AutoPanel, analysis: P.AnalysisPanel, detail: DetailPanel, tools: P.ToolsPanel, drafts: P.DraftsPanel,
};
