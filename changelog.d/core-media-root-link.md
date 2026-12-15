### Fixed

- On Unix, `--extract-media` refuses a media folder that is a symbolic link, also when the folder path ends in `/.` or `:/`. Before, a path such as `media:/` wrote the media into the target of the link.
