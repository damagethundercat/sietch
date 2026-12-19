import { useLayoutEffect, useRef, type ComponentPropsWithoutRef } from "react";

// Keep tab navigation inside the overlay and restore focus to its opener.
export function ModalSurface({ className, ...props }: ComponentPropsWithoutRef<"dialog">) {
  const ref = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return <dialog ref={ref} className={`modal-surface ${className}`} {...props} />;
}
