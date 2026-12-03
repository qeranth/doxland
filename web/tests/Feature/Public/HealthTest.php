<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Support\Session\SealedStore;
use Illuminate\Support\Facades\Route;
use Tests\TestCase;

final class HealthTest extends TestCase
{
    public function test_health_endpoint_answers(): void
    {
        $this->get('http://127.0.0.1/up')->assertOk();
    }

    public function test_the_icon_paths_are_static_files_never_routes(): void
    {
        $this->assertFalse(Route::has('favicon'));
        foreach (['/favicon.ico', '/favicon.svg', '/icons/icon-192.png', '/manifest/classic.webmanifest'] as $path) {
            $response = $this->get($path)->assertNotFound();
            $this->assertSame([], $response->headers->getCookies(), $path);
        }
    }

    public function test_session_cookie_is_hardened(): void
    {
        $this->assertTrue(config('session.http_only'));
        $this->assertFalse(config('session.encrypt'));
        $this->assertInstanceOf(SealedStore::class, app('session.store'));
        $this->assertSame('json', config('session.serialization'));
        $this->assertSame('argon2id', config('hashing.driver'));
        $this->assertTrue(config('hashing.rehash_on_login'));
        $this->assertSame(1, config('hashing.argon.threads'));
    }
}
