import asyncio
import logging
import os

from doxland_scanner.config import ConfigError, LogLevel, load, scrub
from doxland_scanner.logs import configure, emit
from doxland_scanner.service import serve


def main() -> int:
    try:
        config = load(os.environ)
    except ConfigError as exc:
        logger = configure(LogLevel.ERROR)
        emit(logger, logging.ERROR, "invalid configuration", variable=exc.variable)
        return 2
    scrub(os.environ)
    logger = configure(config.log_level)
    try:
        return asyncio.run(serve(config, logger))
    except Exception as exc:
        emit(logger, logging.ERROR, "scanner crashed", error=type(exc).__name__)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
