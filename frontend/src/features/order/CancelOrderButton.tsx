import { useMutation, useMutationState, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { api, errorMessage } from "@/api";
import type { ErrorOverrides } from "@/api/client";
import { Button } from "@/components/ui/button";
import type { Market } from "@/types/Market";
import type { Order } from "@/types/Order";
import { describe } from "./describe";
import { followOrder, refreshAfterOrderChange } from "./follow-order";
import { SIDE_LABELS } from "./labels";

// What DELETE /users/{user_id}/orders/{order_id} answers besides 202 (cancel_order in
// backend/src/v1.rs). 502 and 504 (the engine didn't answer) keep the general wording.
const CANCEL_ERRORS: ErrorOverrides = {
    403: "Only the user who placed this order can cancel it.",
    404: "This order or its market doesn't exist any more.",
    409: "This order can't be cancelled: it has ended, or the trading engine hasn't taken it yet.",
    503: "The trading engine couldn't cancel it right now. Try again in a moment.",
};

// "Cancel" for one of your open orders (isOpen in order-state.ts). The backend hands the
// cancel to the trading engine and answers 202; the order is cancelled once the event
// consumer records the engine's answer, so the button follows the order until then
// (follow-order.ts), with one toast that goes from "Cancelling" to "Order cancelled".
// `market`: words the toast like the order's title, when it's known.
// `size`: "xs" in tables, the normal size on the order page.
export function CancelOrderButton({
    order,
    market,
    size = "xs",
}: {
    order: Order;
    market?: Market;
    size?: "xs" | "default";
}) {
    const queryClient = useQueryClient();
    const mutationKey = ["orders", order.order_id, "cancel"];
    const cancel = useMutation({
        mutationKey,
        mutationFn: () => api.users.cancelOrder(order.user_id, order.order_id),
        // returning a promise keeps the mutation pending until the engine's answer is in
        onSuccess: async () => {
            const what = market
                ? `${SIDE_LABELS[order.side]} ${describe(order, market)}`
                : `${SIDE_LABELS[order.side]} order in ${order.market}`;
            const id = toast.loading("Cancelling the order", { description: what });
            refreshAfterOrderChange(queryClient, order);
            const { done } = await followOrder(
                queryClient,
                order,
                (current) => {
                    if (current.status === "cancelled") {
                        toast.success("Order cancelled", { id, description: what });
                        return true;
                    }
                    if (current.status === "filled" || current.status === "expired") {
                        toast(`The order ${current.status} before it was cancelled`, {
                            id,
                            description: what,
                        });
                        return true;
                    }
                    return false;
                },
                20,
            );
            if (!done) {
                toast("Cancel sent", {
                    id,
                    description: `${what}. The trading engine hasn't confirmed it yet: the order shows as cancelled once it does.`,
                });
            }
        },
        onError: (error) =>
            toast.error("Couldn't cancel the order", {
                description: errorMessage(error, CANCEL_ERRORS),
            }),
    });
    // New TanStack: useMutationState reads the mutations in the shared cache, so every
    // Cancel button for this order (in a list and on the order page) knows one is under way
    const busy =
        useMutationState({ filters: { mutationKey, status: "pending" } }).length > 0;

    return (
        <Button
            variant="outline"
            size={size}
            disabled={busy}
            // "Cancel" alone is ambiguous in a list of orders
            aria-label={busy ? "Cancelling the order" : "Cancel order"}
            onClick={(event) => {
                // the row behind it opens the order when clicked
                event.stopPropagation();
                cancel.mutate();
            }}>
            {busy ? "Cancelling..." : size === "xs" ? "Cancel" : "Cancel order"}
        </Button>
    );
}
