// The WMIC wrapper is a JS-only package without type definitions of its own.
declare module "wmi-client" {
    const wmiClient: any;
    export = wmiClient;
}