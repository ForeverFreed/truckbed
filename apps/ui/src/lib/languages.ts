/**
 * Language codes (docs/decisions.md, "Default audio and subtitle languages"). Files tag tracks
 * with ISO 639-2 in either form (`ger`, `deu`), sometimes ISO 639-1 (`de`) or with a region
 * (`pt-BR`); the server stores ISO 639-2/B (`ger`). Every form of a language counts as one.
 * The server keeps the same table (`crates/core/src/language.rs`); a test there holds the two
 * equal, so keep one entry per line.
 */

/** Every ISO 639-1 language: [ISO 639-1, ISO 639-2/B, ISO 639-2/T when it differs]. */
const TABLE: readonly (readonly [string, string, string?])[] = [
  ["aa", "aar"],
  ["ab", "abk"],
  ["ae", "ave"],
  ["af", "afr"],
  ["ak", "aka"],
  ["am", "amh"],
  ["an", "arg"],
  ["ar", "ara"],
  ["as", "asm"],
  ["av", "ava"],
  ["ay", "aym"],
  ["az", "aze"],
  ["ba", "bak"],
  ["be", "bel"],
  ["bg", "bul"],
  ["bi", "bis"],
  ["bm", "bam"],
  ["bn", "ben"],
  ["bo", "tib", "bod"],
  ["br", "bre"],
  ["bs", "bos"],
  ["ca", "cat"],
  ["ce", "che"],
  ["ch", "cha"],
  ["co", "cos"],
  ["cr", "cre"],
  ["cs", "cze", "ces"],
  ["cu", "chu"],
  ["cv", "chv"],
  ["cy", "wel", "cym"],
  ["da", "dan"],
  ["de", "ger", "deu"],
  ["dv", "div"],
  ["dz", "dzo"],
  ["ee", "ewe"],
  ["el", "gre", "ell"],
  ["en", "eng"],
  ["eo", "epo"],
  ["es", "spa"],
  ["et", "est"],
  ["eu", "baq", "eus"],
  ["fa", "per", "fas"],
  ["ff", "ful"],
  ["fi", "fin"],
  ["fj", "fij"],
  ["fo", "fao"],
  ["fr", "fre", "fra"],
  ["fy", "fry"],
  ["ga", "gle"],
  ["gd", "gla"],
  ["gl", "glg"],
  ["gn", "grn"],
  ["gu", "guj"],
  ["gv", "glv"],
  ["ha", "hau"],
  ["he", "heb"],
  ["hi", "hin"],
  ["ho", "hmo"],
  ["hr", "hrv"],
  ["ht", "hat"],
  ["hu", "hun"],
  ["hy", "arm", "hye"],
  ["hz", "her"],
  ["ia", "ina"],
  ["id", "ind"],
  ["ie", "ile"],
  ["ig", "ibo"],
  ["ii", "iii"],
  ["ik", "ipk"],
  ["io", "ido"],
  ["is", "ice", "isl"],
  ["it", "ita"],
  ["iu", "iku"],
  ["ja", "jpn"],
  ["jv", "jav"],
  ["ka", "geo", "kat"],
  ["kg", "kon"],
  ["ki", "kik"],
  ["kj", "kua"],
  ["kk", "kaz"],
  ["kl", "kal"],
  ["km", "khm"],
  ["kn", "kan"],
  ["ko", "kor"],
  ["kr", "kau"],
  ["ks", "kas"],
  ["ku", "kur"],
  ["kv", "kom"],
  ["kw", "cor"],
  ["ky", "kir"],
  ["la", "lat"],
  ["lb", "ltz"],
  ["lg", "lug"],
  ["li", "lim"],
  ["ln", "lin"],
  ["lo", "lao"],
  ["lt", "lit"],
  ["lu", "lub"],
  ["lv", "lav"],
  ["mg", "mlg"],
  ["mh", "mah"],
  ["mi", "mao", "mri"],
  ["mk", "mac", "mkd"],
  ["ml", "mal"],
  ["mn", "mon"],
  ["mr", "mar"],
  ["ms", "may", "msa"],
  ["mt", "mlt"],
  ["my", "bur", "mya"],
  ["na", "nau"],
  ["nb", "nob"],
  ["nd", "nde"],
  ["ne", "nep"],
  ["ng", "ndo"],
  ["nl", "dut", "nld"],
  ["nn", "nno"],
  ["no", "nor"],
  ["nr", "nbl"],
  ["nv", "nav"],
  ["ny", "nya"],
  ["oc", "oci"],
  ["oj", "oji"],
  ["om", "orm"],
  ["or", "ori"],
  ["os", "oss"],
  ["pa", "pan"],
  ["pi", "pli"],
  ["pl", "pol"],
  ["ps", "pus"],
  ["pt", "por"],
  ["qu", "que"],
  ["rm", "roh"],
  ["rn", "run"],
  ["ro", "rum", "ron"],
  ["ru", "rus"],
  ["rw", "kin"],
  ["sa", "san"],
  ["sc", "srd"],
  ["sd", "snd"],
  ["se", "sme"],
  ["sg", "sag"],
  ["si", "sin"],
  ["sk", "slo", "slk"],
  ["sl", "slv"],
  ["sm", "smo"],
  ["sn", "sna"],
  ["so", "som"],
  ["sq", "alb", "sqi"],
  ["sr", "srp"],
  ["ss", "ssw"],
  ["st", "sot"],
  ["su", "sun"],
  ["sv", "swe"],
  ["sw", "swa"],
  ["ta", "tam"],
  ["te", "tel"],
  ["tg", "tgk"],
  ["th", "tha"],
  ["ti", "tir"],
  ["tk", "tuk"],
  ["tl", "tgl"],
  ["tn", "tsn"],
  ["to", "ton"],
  ["tr", "tur"],
  ["ts", "tso"],
  ["tt", "tat"],
  ["tw", "twi"],
  ["ty", "tah"],
  ["ug", "uig"],
  ["uk", "ukr"],
  ["ur", "urd"],
  ["uz", "uzb"],
  ["ve", "ven"],
  ["vi", "vie"],
  ["vo", "vol"],
  ["wa", "wln"],
  ["wo", "wol"],
  ["xh", "xho"],
  ["yi", "yid"],
  ["yo", "yor"],
  ["za", "zha"],
  ["zh", "chi", "zho"],
  ["zu", "zul"],
];

const BY_CODE = new Map<string, readonly [string, string, string?]>();
for (const entry of TABLE) for (const code of entry) if (code) BY_CODE.set(code, entry);

/** The language part of a tag, lower-case: `pt-BR` → `pt`. */
const base = (code: string) => code.split(/[-_]/)[0]!.toLowerCase();

/** The stored form (ISO 639-2/B) of a code in any form, or `null` when it is no language in the table. */
export function canonicalLanguage(code: string | null | undefined): string | null {
  if (!code) return null;
  return BY_CODE.get(base(code))?.[1] ?? null;
}

/**
 * Whether two tags name the same language. Codes outside the table match only themselves;
 * an untagged track (`null`, `und`) matches nothing.
 */
export function sameLanguage(a: string | null | undefined, b: string | null | undefined): boolean {
  if (!a || !b || base(a) === "und" || base(b) === "und") return false;
  return (canonicalLanguage(a) ?? base(a)) === (canonicalLanguage(b) ?? base(b));
}

/** A tag `Intl` understands: ISO 639-2 codes become their two-letter form; anything else stays as it is. */
export function intlLanguageTag(code: string): string {
  const entry = code.length === 3 ? BY_CODE.get(code.toLowerCase()) : undefined;
  return entry ? entry[0] : code;
}

/**
 * The languages the settings offer as defaults (stored codes): the ones films and series are
 * commonly dubbed or subtitled in. A short list reads better with a remote than all 183.
 */
export const OFFERED_LANGUAGES: readonly string[] = (
  "eng spa fre ger ita por dut swe nor dan fin ice pol cze slo hun rum bul gre tur rus ukr srp hrv slv est lav lit " +
  "ara heb per hin ben tam tel urd tha vie ind may tgl jpn kor chi cat baq glg wel gle afr swa"
).split(" ");
