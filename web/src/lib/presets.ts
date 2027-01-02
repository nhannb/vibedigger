/** Three ways to set the qualities and size limits. Not stored: recognised from the values. */
import type { Preferences, Target } from "./api.ts";

export type Preset = Pick<
  Preferences,
  "targets" | "good_enough" | "max_mb" | "lossless_mb_min" | "lossy_mb_min"
>;

const target = (label: string, values: Partial<Target>) =>
  ({
    label,
    format: null,
    bit_depth: null,
    min_sample_rate: null,
    max_sample_rate: null,
    min_bitrate: null,
    ...values,
  }) satisfies Target;
const flac = (label: string, bit_depth: number, min_sample_rate: number | null = null) =>
  target(label, { format: "flac", bit_depth, min_sample_rate });
const mp3 = (label: string, min_bitrate: number) => target(label, { format: "mp3", min_bitrate });

const hires = [192_000, 96_000, 48_000, 44_100].map((rate) =>
  flac(`FLAC 24-bit, ${rate / 1000} kHz`, 24, rate),
);
const usual = { max_mb: 100, lossless_mb_min: 15, lossy_mb_min: 3 };

export const presets = {
  Best: {
    targets: [...hires, flac("FLAC 16-bit", 16), mp3("MP3 320", 320)],
    good_enough: 3,
    // 24-bit 192 kHz stereo is 69 MB a minute before compression.
    max_mb: 500,
    lossless_mb_min: 50,
    lossy_mb_min: 3,
  },
  // The server's defaults.
  Balanced: {
    targets: [
      ...hires,
      flac("FLAC 16-bit", 16),
      mp3("MP3 320", 320),
      mp3("MP3 256", 256),
      mp3("MP3 192", 192),
    ],
    good_enough: 4,
    ...usual,
  },
  Small: { targets: [mp3("MP3 320", 320), mp3("MP3 256", 256)], good_enough: 0, ...usual },
} satisfies Record<string, Preset>;

const fields = [
  "label",
  "format",
  "bit_depth",
  "min_sample_rate",
  "max_sample_rate",
  "min_bitrate",
] as const;

/** One text for values that mean the same. A field that is not there is as `null`. */
const key = (values: Preset) =>
  JSON.stringify([
    values.targets.map((t) => fields.map((field) => t[field] ?? null)),
    values.good_enough,
    values.max_mb,
    values.lossless_mb_min,
    values.lossy_mb_min,
  ]);

export const recognise = (values: Preset): keyof typeof presets | "Custom" =>
  (Object.keys(presets) as (keyof typeof presets)[]).find(
    (name) => key(presets[name]) === key(values),
  ) ?? "Custom";

/**
 * Whether the fields under Custom are open. They open for values that match no preset, and
 * then stay, so that they do not go away from under someone who types.
 */
export const stays = (open: boolean, values: Preset) => open || recognise(values) === "Custom";

export function apply(preferences: Preset, name: keyof typeof presets) {
  Object.assign(preferences, structuredClone(presets[name]));
}
