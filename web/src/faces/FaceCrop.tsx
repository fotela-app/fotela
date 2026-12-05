import { useState } from "react";
import { cropUrl, type Face } from "./answers";

/**
 * A face, round, `size` px on screen (asked for at twice that, for sharp screens). Without a face, or when the crop
 * cannot be had, a grey disc of the same size, so that nothing moves.
 */
export function FaceCrop({ face, size, className = "" }: { face: Face | undefined; size: number; className?: string }) {
  const url = face === undefined ? undefined : cropUrl(face, size * 2);
  const [failed, setFailed] = useState<string | null>(null);
  const style = { width: size, height: size };
  if (url === undefined || failed === url) return <span aria-hidden="true" style={style} className={`inline-block flex-none rounded-full bg-tile ${className}`} />;
  return <img src={url} alt="" style={style} onError={() => setFailed(url)} className={`flex-none rounded-full bg-tile object-cover ${className}`} />;
}
