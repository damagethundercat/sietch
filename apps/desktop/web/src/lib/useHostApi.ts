import { useState } from "react";
import { apiFor, getActiveHostId } from "../api";

/**
 * The API of the host that was active when the component mounted. Work it started keeps going to that host after
 * a switch. The component needs a key that changes with the host.
 */
export const useHostApi = () => useState(() => apiFor(getActiveHostId()))[0];
