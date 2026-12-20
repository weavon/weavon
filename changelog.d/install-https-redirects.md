### Fixed

- `install.sh` with `wget` stops when a download from an HTTPS address redirects to a URL that is not HTTPS. Before this change, only the installation with `curl` did this check. An old BusyBox `wget` that cannot print the response headers still installs without the check.
- The `latest` tag of the container image moves only for the newest release. A manual run of the workflow for an older release keeps `latest` where it is.
- Open Address in the VS Code extension reads an address with a long run of spaces without a delay.
