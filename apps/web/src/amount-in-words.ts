const SMALL = [
  "zéro", "un", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf",
  "dix", "onze", "douze", "treize", "quatorze", "quinze", "seize",
];
const TENS = ["", "dix", "vingt", "trente", "quarante", "cinquante", "soixante"];

function belowHundred(value: number): string {
  if (value < SMALL.length) return SMALL[value];
  if (value < 20) return `dix-${SMALL[value - 10]}`;
  if (value < 70) {
    const ten = Math.floor(value / 10);
    const unit = value % 10;
    if (!unit) return TENS[ten];
    return `${TENS[ten]}${unit === 1 ? " et " : "-"}${SMALL[unit]}`;
  }
  if (value < 80) return `soixante-${belowHundred(value - 60)}`;
  if (value === 80) return "quatre-vingts";
  return `quatre-vingt-${belowHundred(value - 80)}`;
}

function belowThousand(value: number): string {
  if (value < 100) return belowHundred(value);
  const hundreds = Math.floor(value / 100);
  const rest = value % 100;
  const prefix = hundreds === 1 ? "cent" : `${SMALL[hundreds]} cent${rest ? "" : "s"}`;
  return rest ? `${prefix} ${belowHundred(rest)}` : prefix;
}

function integerWords(value: number): string {
  if (value < 1_000) return belowThousand(value);
  if (value < 1_000_000) {
    const thousands = Math.floor(value / 1_000);
    const rest = value % 1_000;
    const prefix = thousands === 1 ? "mille" : `${belowThousand(thousands)} mille`;
    return rest ? `${prefix} ${belowThousand(rest)}` : prefix;
  }
  const millions = Math.floor(value / 1_000_000);
  const rest = value % 1_000_000;
  const prefix = `${integerWords(millions)} million${millions > 1 ? "s" : ""}`;
  return rest ? `${prefix} ${integerWords(rest)}` : prefix;
}

export function amountInFrenchWords(cents: number): string {
  const safe = Math.max(0, Math.trunc(cents));
  const dirhams = Math.floor(safe / 100);
  const centimes = safe % 100;
  const dirhamLabel = dirhams > 1 ? "dirhams" : "dirham";
  const centimeLabel = centimes > 1 ? "centimes" : "centime";
  return `${integerWords(dirhams)} ${dirhamLabel}${centimes ? ` et ${integerWords(centimes)} ${centimeLabel}` : ""}`;
}

