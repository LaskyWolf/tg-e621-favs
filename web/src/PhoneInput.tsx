import { useEffect, useState } from "react";
import { AsYouType, getCountries, getCountryCallingCode, parsePhoneNumberFromString, type CountryCode } from "libphonenumber-js/min";

// One small file per flag, fetched only when its country is picked.
const flags = import.meta.glob<string>("../node_modules/country-flag-icons/3x2/*.svg", { query: "?url", import: "default" });
const regionNames = new Intl.DisplayNames(["en"], { type: "region" });

const countries = getCountries()
  .map((code) => ({ code, name: regionNames.of(code) ?? code, dial: getCountryCallingCode(code) }))
  .sort((a, b) => a.name.localeCompare(b.name));

/** The country of the first browser language that names one, such as IT for it-IT. */
function guessCountry(): CountryCode | "" {
  for (const language of navigator.languages) {
    const region = new Intl.Locale(language).maximize().region;
    if (region && countries.some((country) => country.code === region)) return region as CountryCode;
  }
  return "";
}

function Flag({ country }: { country: CountryCode | "" }) {
  const [loaded, setLoaded] = useState<{ country: string; url: string } | null>(null);
  useEffect(() => {
    const load = country && flags[`../node_modules/country-flag-icons/3x2/${country}.svg`];
    if (!load) return;
    let current = true;
    load().then((url) => { if (current) setLoaded({ country, url }); },
      (problem: unknown) => console.error(`[developer] The flag of ${country} did not load:`, problem));
    return () => { current = false; };
  }, [country]);
  return <span className="phone-flag">{loaded?.country === country && <img src={loaded.url} alt="" />}</span>;
}

/** The digits after the country code, without the national prefix people dial at home (UK 07… → 7…, US 1… → …). */
function local(country: CountryCode | "", typed: string): string {
  const digits = typed.replace(/\D/g, "");
  // Short numbers don't parse yet; they show as typed until they do.
  return country ? parsePhoneNumberFromString(digits, country)?.nationalNumber ?? digits : digits;
}

/** "+39 371 345 6255" → "371 345 6255": the country code is shown beside the field. */
const withoutCode = (formatted: string) => formatted.replace(/^\+\d+\s*/, "");

/**
 * A country picker and a number field that groups the digits the way the country writes them (Italy: 371 345 6255).
 * Submits one hidden field, `name`, holding the full number with its country code, such as +393713456255.
 * Typing or pasting a number that starts with + picks its country.
 */
export default function PhoneInput({ name, label }: { name: string; label: string }) {
  const [country, setCountry] = useState<CountryCode | "">(guessCountry);
  const [typed, setTyped] = useState("");

  const dial = country ? getCountryCallingCode(country) : "";
  const digits = local(country, typed);
  const full = dial && digits ? parsePhoneNumberFromString(`+${dial}${digits}`)?.number ?? `+${dial}${digits}` : "";

  function type(value: string) {
    if (value.trim().startsWith("+")) {
      const formatter = new AsYouType();
      const formatted = formatter.input(value);
      const found = formatter.getCountry();
      if (found) setCountry(found);
      setTyped(found ? withoutCode(formatted) : value);
      return;
    }
    const next = local(country, value);
    setTyped(dial && next ? withoutCode(new AsYouType().input(`+${dial}${next}`)) : value);
  }

  return (
    <div className="phone">
      <label className="phone-country">
        <span>Country</span>
        <span className="phone-select">
          <Flag country={country} />
          {/* WebKitGTK does not redraw attr() when the attribute changes: a new element per code does. */}
          <span key={dial} className="phone-dial" data-dial={dial ? `+${dial}` : "Choose"} />
          <select value={country} required autoComplete="tel-country-code"
                  onChange={(event) => { setCountry(event.target.value as CountryCode); setTyped(""); }}>
            <option value="" disabled>Choose…</option>
            {countries.map((option) => (
              <option key={option.code} value={option.code}>{option.name} +{option.dial}</option>
            ))}
          </select>
        </span>
      </label>
      <label className="phone-number">
        <span>{label}</span>
        <span className="phone-field">
          <input type="tel" value={typed} onChange={(event) => type(event.target.value)}
                 placeholder={country === "IT" ? "333 000 0000" : undefined}
                 autoComplete="tel-national" required autoFocus />
        </span>
      </label>
      <input type="hidden" name={name} value={full} />
    </div>
  );
}
