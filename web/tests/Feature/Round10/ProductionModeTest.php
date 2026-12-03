<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Http\Middleware\TrackPageView;
use App\Models\User;
use FilesystemIterator;
use GuzzleHttp\Promise\PromiseInterface;
use Illuminate\Contracts\Console\Kernel as ConsoleKernel;
use Illuminate\Foundation\Application;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Routing\Route as RoutingRoute;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Route;
use Illuminate\Testing\TestResponse;
use RecursiveDirectoryIterator;
use RecursiveIteratorIterator;
use RuntimeException;
use SplFileInfo;
use Symfony\Component\HttpFoundation\Request as SymfonyRequest;
use Symfony\Component\HttpFoundation\Response;
use Symfony\Component\Process\Process;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ProductionModeTest extends TestCase
{
    use RefreshDatabase {
        migrateFreshUsing as private freshDefaults;
    }
    use UsesAccounts;

    public const HOST = 'doxland.test';

    public const CACHES = ['APP_CONFIG_CACHE' => 'config.php', 'APP_ROUTES_CACHE' => 'routes.php', 'APP_EVENTS_CACHE' => 'events.php', 'APP_SERVICES_CACHE' => 'services.php', 'APP_PACKAGES_CACHE' => 'packages.php'];

    public const SAMPLES = ['id' => 'AbCdEf123456', 'uuid' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b6c', 'username' => 'bob_02', 'tag' => 'ink', 'cursor' => 'AbCdEfGhIjKlMnOpQr',
        'gid' => 'AbCdEfGhIjKlMnOpQrStuA', 'n' => '2', 'a' => '1', 'b' => '2', 'view' => 'code', 'kind' => 'code', 'week' => '2026-w45', 'date' => '2026-11-01', 'position' => '0',
        'variant' => 'thumb', 'att' => 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'product' => 'rich', 'ref' => 'abcdefghjkmnpqrs', 'dashed' => 'abcd-efgh-jkmn-pqrs', 'seq' => '1',
        'query' => 'hello', 'prefix' => 'in', 'status' => 'held', 'target' => 'paste', 'state' => 'dead', 'rank' => 'rich', 'token' => 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
        'path' => 'browse', 'rest' => 'config'];

    public const FORBIDDEN = [400, 419, 500];

    private static ?string $directory = null;

    public function createApplication(): Application
    {
        $directory = self::caches();
        $paths = [];
        foreach (self::CACHES as $variable => $file) {
            $paths[$variable] = $directory.'/'.$file;
        }
        self::export($paths);
        try {
            $app = require Application::inferBasePath().'/bootstrap/app.php';
            if (! $app instanceof Application) {
                throw new RuntimeException('bootstrap/app.php must return the application');
            }
            $app->make(ConsoleKernel::class)->bootstrap();
        } finally {
            self::export(array_fill_keys(array_keys($paths), null));
        }

        return $app;
    }

    /** @param array<string, string|null> $values */
    private static function export(array $values): void
    {
        foreach ($values as $name => $value) {
            if ($value === null) {
                putenv($name);
                unset($_ENV[$name], $_SERVER[$name]);
            } else {
                putenv($name.'='.$value);
                $_ENV[$name] = $value;
                $_SERVER[$name] = $value;
            }
        }
    }

    private static function caches(): string
    {
        if (self::$directory !== null) {
            return self::$directory;
        }
        $base = Application::inferBasePath();
        $directory = $base.'/storage/framework/testing/prod-'.bin2hex(random_bytes(6));
        if (! mkdir($directory.'/views', 0700, true)) {
            throw new RuntimeException('cannot create the production cache directory');
        }
        $env = [
            'APP_ENV' => 'production',
            'ARGON_MEMORY' => '65536',
            'ARGON_TIME' => '3',
            'APP_DEBUG' => 'false',
            'APP_URL' => 'https://'.self::HOST,
            'SESSION_SECURE_COOKIE' => 'true',
            'SESSION_DRIVER' => 'array',
            'CACHE_STORE' => 'array',
            'QUEUE_CONNECTION' => 'sync',
            'LOG_CHANNEL' => 'discard',
            'DB_DATABASE' => 'doxland_web_test',
            'REDIS_DB' => '2',
            'REDIS_CACHE_DB' => '2',
            'DOXLAND_DB_PERSISTENT' => 'off',
            'DOXLAND_CORE_INTERNAL_URL' => 'http://127.0.0.1:21091',
            'DOXLAND_KEYD_SOCKET' => '/run/doxland/keyd-unused.sock',
            'DOXLAND_TRACE_SAMPLE_RATIO' => '0',
            'DOXLAND_OTLP_ENDPOINT' => '',
            'VIEW_COMPILED_PATH' => $directory.'/views',
            'SHELL_VERBOSITY' => '0',
        ];
        foreach (self::CACHES as $variable => $file) {
            $env[$variable] = $directory.'/'.$file;
        }
        foreach (['config:cache', 'route:cache', 'event:cache', 'view:cache'] as $command) {
            $process = new Process([PHP_BINARY, $base.'/artisan', $command, '--no-interaction'], $base, $env, null, 300);
            $process->run();
            if (! $process->isSuccessful()) {
                throw new RuntimeException($command.' failed in the production mode ('.$process->getExitCode().'): '.mb_substr($process->getErrorOutput().$process->getOutput(), 0, 2000));
            }
        }
        self::$directory = $directory;

        return $directory;
    }

    protected function setUp(): void
    {
        SymfonyRequest::setTrustedHosts([]);
        parent::setUp();
        Http::fake(fn (Request $request): PromiseInterface => $this->serviceResponse($request) ?? Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
    }

    protected function tearDown(): void
    {
        parent::tearDown();
        SymfonyRequest::setTrustedHosts([]);
    }

    public static function tearDownAfterClass(): void
    {
        $directory = self::$directory;
        self::$directory = null;
        if ($directory !== null && is_dir($directory)) {
            $entries = new RecursiveIteratorIterator(new RecursiveDirectoryIterator($directory, FilesystemIterator::SKIP_DOTS), RecursiveIteratorIterator::CHILD_FIRST);
            foreach ($entries as $entry) {
                if ($entry instanceof SplFileInfo) {
                    $entry->isDir() && ! $entry->isLink() ? rmdir($entry->getPathname()) : unlink($entry->getPathname());
                }
            }
            rmdir($directory);
        }
        parent::tearDownAfterClass();
    }

    /** @return array<string, mixed> */
    protected function migrateFreshUsing(): array
    {
        $options = ['--force' => true];
        $defaults = $this->freshDefaults();
        foreach (is_array($defaults) ? $defaults : [] as $name => $value) {
            if (is_string($name)) {
                $options[$name] = $value;
            }
        }

        return $options;
    }

    /**
     * @param  array<string, string>  $server
     * @param  array<string, string>  $parameters
     * @return TestResponse<Response>
     */
    private function through(string $method, string $path, array $server = [], array $parameters = []): TestResponse
    {
        return $this->call($method, 'http://'.self::HOST.$path, $parameters, $this->prepareCookiesForRequest(), [], $server + [
            'HTTP_HOST' => self::HOST,
            'HTTP_X_FORWARDED_PROTO' => 'https',
            'HTTP_X_FORWARDED_FOR' => '203.0.113.9',
            'HTTP_X_FORWARDED_HOST' => self::HOST,
            'HTTP_X_FORWARDED_PORT' => '443',
            'REMOTE_ADDR' => '127.0.0.1',
            'HTTP_ACCEPT_LANGUAGE' => 'en',
        ]);
    }

    /** @return list<string> */
    private static function pages(bool $staff): array
    {
        $paths = [];
        foreach (Route::getRoutes()->getRoutes() as $route) {
            $name = $route->getName();
            if (! $route instanceof RoutingRoute || ! is_string($name) || ! in_array('GET', $route->methods(), true)
                || str_starts_with($name, 'api.') || str_starts_with($name, 'internal.') || in_array($name, TrackPageView::NOT_PAGES, true)
                || ($staff !== str_starts_with($name, 'admin.'))) {
                continue;
            }
            $parameters = [];
            foreach ($route->parameterNames() as $parameter) {
                if (is_string($parameter)) {
                    $parameters[$parameter] = self::SAMPLES[$parameter] ?? 'x';
                }
            }
            $paths[] = (string) parse_url(route($name, $parameters, false), PHP_URL_PATH);
        }

        return array_values(array_unique($paths));
    }

    /** @param TestResponse<Response> $response */
    private function assertProductionAnswer(TestResponse $response, string $path): void
    {
        $this->assertNotContains($response->getStatusCode(), self::FORBIDDEN, $path);
        $this->assertSame('max-age=63072000; includeSubDomains; preload', $response->headers->get('Strict-Transport-Security'), $path);
        $html = (string) $response->getContent();
        if (! str_contains((string) $response->headers->get('Content-Type'), 'text/html')) {
            return;
        }
        $this->assertStringNotContainsString('vendor/laravel', $html, $path);
        $this->assertStringNotContainsString('Stack trace', $html, $path);
        preg_match_all('#<form\b[^>]*\bmethod="post"[^>]*>(.*?)</form>#si', $html, $forms);
        foreach ($forms[1] as $index => $body) {
            $this->assertTrue(str_contains($body, 'name="_token"') || str_contains($body, 'name="form_token"'), $path.' form '.$index.' carries no token');
        }
        foreach ($response->headers->getCookies() as $cookie) {
            $this->assertTrue($cookie->isSecure(), $path.' cookie '.$cookie->getName());
        }
    }

    public function test_the_application_runs_from_its_production_caches(): void
    {
        $this->assertTrue($this->app->configurationIsCached());
        $this->assertTrue($this->app->routesAreCached());
        $this->assertTrue($this->app->eventsAreCached());
        $this->assertSame('production', $this->app->environment());
        $this->assertFalse(config('app.debug'));
        $this->assertSame('__Host-doxland_session', config('session.cookie'));
        $compiled = config('view.compiled');
        $this->assertIsString($compiled);
        $this->assertNotNull(self::$directory);
        $this->assertSame(self::$directory.'/views', $compiled);
    }

    public function test_every_page_answers_guests_without_a_host_csrf_or_server_error(): void
    {
        foreach (self::pages(false) as $path) {
            $this->assertProductionAnswer($this->through('GET', $path), $path);
        }
    }

    public function test_every_page_answers_a_member_and_staff_without_a_host_csrf_or_server_error(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        foreach (self::pages(false) as $path) {
            $this->assertProductionAnswer($this->through('GET', $path), $path);
        }
        $staff = $this->staff('admin', 'root_admin');
        $this->signIn($staff);
        $this->assertInstanceOf(User::class, $staff);
        foreach (self::pages(true) as $path) {
            $this->assertProductionAnswer($this->through('GET', $path), $path);
        }
    }

    public function test_a_guest_form_posts_with_its_token_and_a_foreign_host_is_refused(): void
    {
        $page = $this->through('GET', '/language')->assertOk();
        preg_match('#name="_token" value="([^"]+)"#', (string) $page->getContent(), $match);
        $token = $match[1] ?? '';
        $this->assertNotSame('', $token);
        $this->through('POST', '/language', ['HTTP_ORIGIN' => 'https://'.self::HOST, 'HTTP_SEC_FETCH_SITE' => 'same-origin'], ['_token' => $token, 'locale' => 'tr'])
            ->assertStatus(303)->assertCookie('__Host-doxland_locale', null, false);
        $this->through('GET', '/', ['HTTP_HOST' => 'evil.example', 'HTTP_X_FORWARDED_HOST' => 'evil.example'])->assertStatus(400);
        $this->through('GET', '/api/v1/config')->assertOk()->assertHeader('Content-Type', 'application/json');
    }
}
