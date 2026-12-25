import { Switch as SwitchPrimitive } from "@base-ui/react/switch";
import { cn } from "cn";

function Switch({ className, ...props }: SwitchPrimitive.Root.Props) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn(
        "inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border border-transparent bg-input p-px outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-surface data-checked:bg-primary data-disabled:cursor-not-allowed data-disabled:opacity-50 forced-colors:border-[ButtonText]",
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        data-slot="switch-thumb"
        className="block size-4 rounded-full bg-white transition-transform data-checked:translate-x-4 motion-reduce:transition-none forced-colors:bg-[ButtonText]"
      />
    </SwitchPrimitive.Root>
  );
}

export { Switch };
