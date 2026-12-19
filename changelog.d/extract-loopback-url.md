### Fixed

- `weavon extract --allow-network` refuses a loopback page URL such as `http://127.0.0.1:8080/` or `http://[::1]:8080/`, in the same way as `http://localhost:8080/`.
