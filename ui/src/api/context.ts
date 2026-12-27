import { createContext, useContext } from "react";
import { type Api, getApi } from ".";

/** Components get the API from here, so that tests can give them another one. */
export const ApiContext = createContext<Api>(getApi());

export const useApi = () => useContext(ApiContext);
