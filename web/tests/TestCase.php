<?php

declare(strict_types=1);

namespace Tests;

use App\Auth\Text;
use App\Keyd\Keyd;
use App\Keyd\LocalKeyd;
use App\Support\Metrics;
use Illuminate\Foundation\Testing\TestCase as BaseTestCase;
use Illuminate\Support\Facades\Redis;
use Illuminate\Support\Uri;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Support\ApiRecorder;

abstract class TestCase extends BaseTestCase
{
    public const KEYD_SEED_HEX = 'c0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedf';

    public const SESSION_COOKIE = 'browser-session';

    private string $stateDirectory = '';

    private ?LocalKeyd $keyd = null;

    protected function setUp(): void
    {
        parent::setUp();
        $keyd = new LocalKeyd((string) hex2bin(self::KEYD_SEED_HEX), 'testing');
        $this->keyd = $keyd;
        $this->app->scoped(Keyd::class, static fn (): LocalKeyd => $keyd);
        $this->stateDirectory = storage_path('framework/testing/state-'.bin2hex(random_bytes(8)));
        config([
            'doxland.core.breaker_file' => $this->stateDirectory.'/core.json',
            'doxland.pay.breaker_file' => $this->stateDirectory.'/pay.json',
            'doxland.tg.breaker_file' => $this->stateDirectory.'/tg.json',
            'doxland.valkey_health_file' => $this->stateDirectory.'/valkey.json',
            'doxland.metrics_spill_file' => $this->stateDirectory.'/metrics.json',
            'doxland.rewrap_state_file' => $this->stateDirectory.'/rewrap.json',
        ]);
    }

    protected function tearDown(): void
    {
        $directory = $this->stateDirectory;
        if ($directory !== '' && is_dir($directory)) {
            foreach (scandir($directory) ?: [] as $entry) {
                if ($entry !== '.' && $entry !== '..') {
                    unlink($directory.'/'.$entry);
                }
            }
            rmdir($directory);
        }
        parent::tearDown();
    }

    protected function keyd(): LocalKeyd
    {
        return $this->keyd ?? $this->fail('the key service is not set up');
    }

    protected function stateDirectory(): string
    {
        return $this->stateDirectory;
    }

    /**
     * @param  string  $method
     * @param  Uri|string  $uri
     * @param  array<array-key, mixed>  $parameters
     * @param  array<array-key, mixed>  $cookies
     * @param  array<array-key, mixed>  $files
     * @param  array<array-key, mixed>  $server
     * @param  string|null  $content
     * @return TestResponse<Response>
     */
    public function call($method, $uri, $parameters = [], $cookies = [], $files = [], $server = [], $content = null)
    {
        $response = parent::call($method, $uri, $parameters, $cookies, $files, $server, $content);
        ApiRecorder::record(static::class.'::'.$this->name(), $method, (string) $uri, $content, $response->baseResponse);
        $name = config()->string('session.cookie');
        foreach ($response->baseResponse->headers->getCookies() as $cookie) {
            if ($cookie->getName() !== $name) {
                continue;
            }
            $value = $cookie->getValue();
            if ($cookie->isCleared() || $value === null || $value === '') {
                unset($this->defaultCookies[$name]);
            } else {
                $this->defaultCookies[$name] = self::SESSION_COOKIE;
            }
        }

        return $response;
    }

    /** @param array<string, mixed> $data */
    protected function withGuestSession(array $data): static
    {
        return $this->withSession($data)->withCookie(config()->string('session.cookie'), self::SESSION_COOKIE);
    }

    protected function forgetSessionCookie(): void
    {
        unset($this->defaultCookies[config()->string('session.cookie')]);
    }

    /** @param array<string, string> $labels */
    protected function metric(string $name, array $labels = []): int
    {
        $value = Redis::connection()->command('hget', [Metrics::KEY, Metrics::field($name, $labels)]);

        return is_numeric($value) ? (int) $value : 0;
    }

    protected static function bracket(string $text): string
    {
        return '[&nbsp;'.e($text).'&nbsp;]';
    }

    /** @param array<string, string|int> $replace */
    protected function lang(string $key, array $replace = [], ?string $locale = null): string
    {
        if ($locale === null) {
            return Text::get($key, $replace);
        }
        $text = __($key, $replace, $locale);

        return is_string($text) ? $text : $key;
    }
}
