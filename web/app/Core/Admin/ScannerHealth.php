<?php

declare(strict_types=1);

namespace App\Core\Admin;

use App\Support\Metrics;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\Client\Factory as HttpFactory;
use Throwable;

final readonly class ScannerHealth
{
    public const UP = 'up';

    public const DOWN = 'down';

    private const DEFAULT_URL = 'http://127.0.0.1:21095/healthz';

    private const CACHE_KEY = 'admin-scanner-health';

    private const TTL = 15;

    public function __construct(
        private HttpFactory $http,
        private Cache $cache,
        private ValkeyHealth $valkey,
        private Metrics $metrics,
    ) {}

    public function status(): string
    {
        $cacheable = $this->valkey->available();
        if ($cacheable) {
            try {
                $cached = $this->cache->get(self::CACHE_KEY);
                if ($cached === self::UP || $cached === self::DOWN) {
                    return $cached;
                }
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
                $cacheable = false;
            }
        }
        $status = $this->probe();
        if ($cacheable) {
            try {
                $this->cache->put(self::CACHE_KEY, $status, self::TTL);
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
            }
        }

        return $status;
    }

    private function probe(): string
    {
        $url = config('doxland.scanner_health_url', self::DEFAULT_URL);
        if (! is_string($url) || preg_match('#\Ahttp://127\.0\.0\.1:[0-9]{2,5}/healthz\z#', $url) !== 1) {
            return self::DOWN;
        }
        try {
            $response = $this->http
                ->connectTimeout(1)
                ->timeout(2)
                ->withoutRedirecting()
                ->withOptions(['proxy' => ['no' => ['*']], 'http_errors' => false])
                ->get($url);
        } catch (Throwable $exception) {
            $this->metrics->degraded('scanner', 'health_probe', $exception);

            return self::DOWN;
        }

        return $response->status() === 200 ? self::UP : self::DOWN;
    }
}
