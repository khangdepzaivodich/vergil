import { Camera } from "lucide-react";

export function SnipIntroView() {
  return (
    <div className="pointer-events-none flex h-screen w-screen items-center justify-center bg-transparent select-none">
      <div className="flex items-center gap-3 rounded-2xl border border-white/20 bg-zinc-950/92 px-4 py-2.5 shadow-2xl backdrop-blur-md">
        <div className="relative flex h-8 w-8 items-center justify-center rounded-xl border border-white/20 bg-white/10">
          <span className="absolute inset-0 rounded-xl border border-sky-400/60 animate-ping" />
          <Camera className="h-4 w-4 text-white" aria-hidden="true" />
        </div>
        <div className="leading-tight">
          <p className="text-xs font-semibold tracking-wide text-white">
            Vergil Snip
          </p>
          <p className="text-[11px] text-zinc-300">Đang chuẩn bị vùng chụp...</p>
        </div>
      </div>
    </div>
  );
}
