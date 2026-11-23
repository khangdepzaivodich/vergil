import { Globe } from "lucide-react";
import { siBrave, siFirefoxbrowser, siGooglechrome, siOpera, siVivaldi } from "simple-icons";

interface Props {
  name: string;
  className?: string;
}

interface Brand {
  path: string;
  hex: string;
}

function detect(name: string): Brand | "edge" | null {
  const n = name.toLowerCase();
  if (n.includes("brave")) return siBrave;
  if (n.includes("edge")) return "edge";
  if (n.includes("firefox")) return siFirefoxbrowser;
  if (n.includes("opera")) return siOpera;
  if (n.includes("vivaldi")) return siVivaldi;
  if (n.includes("chrome")) return siGooglechrome;
  return null;
}

export function BrowserIcon({ name, className = "h-4 w-4" }: Props) {
  const brand = detect(name);
  if (brand === "edge") {
    return (
      <svg viewBox="0 0 24 24" className={className} aria-hidden="true">
        <circle cx="12" cy="12" r="11" fill="#0c8bd9" />
        <path d="M3 13 C3 7 9 5 13 6 C18 7 19 12 18 14 L9 14 C9 17 14 18 17 16 C15 21 7 22 4 17 Z" fill="#35c27a" />
      </svg>
    );
  }
  if (brand) {
    return (
      <svg viewBox="0 0 24 24" className={className} fill={`#${brand.hex}`} aria-hidden="true">
        <path d={brand.path} />
      </svg>
    );
  }
  return <Globe className={`${className} text-zinc-500`} aria-hidden="true" />;
}
