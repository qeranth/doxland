<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Support\CodePrefs;
use Illuminate\Cookie\Middleware\EncryptCookies;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class CodePrefsTest extends TestCase
{
    use FakesCore;

    public function test_the_preference_cookie_is_hardened_plain_and_returns_safely(): void
    {
        $response = $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '0', 'return_to' => '/p/Ab3dE5gH9jK1/as/code']);
        $response->assertStatus(303)->assertRedirect('/p/Ab3dE5gH9jK1/as/code');
        $cookie = $response->getCookie('doxland_code', false);
        $this->assertNotNull($cookie);
        $this->assertSame('w1n0', $cookie->getValue());
        $this->assertTrue($cookie->isHttpOnly());
        $this->assertFalse($cookie->isSecure());
        $this->assertSame('lax', $cookie->getSameSite());
        $this->assertSame('/', $cookie->getPath());
        $this->assertNull($cookie->getDomain());
        $this->assertEqualsWithDelta(time() + CodePrefs::MINUTES * 60, $cookie->getExpiresTime(), 5);
        $this->assertTrue($this->app->make(EncryptCookies::class)->isDisabled('doxland_code'));
        $this->assertTrue($this->app->make(EncryptCookies::class)->isDisabled('__Host-doxland_code'));

        foreach (['w0n0', 'w0n1', 'w1n1'] as $value) {
            $set = $this->post('/prefs/code', ['wrap' => $value[1], 'numbers' => $value[3], 'return_to' => '/p/Ab3dE5gH9jK1'])->getCookie('doxland_code', false);
            $this->assertSame($value, $set?->getValue());
        }
    }

    public function test_values_outside_zero_and_one_change_nothing(): void
    {
        foreach ([
            ['wrap' => '2', 'numbers' => '0'],
            ['wrap' => '1'],
            ['numbers' => '1'],
            ['wrap' => 'on', 'numbers' => '1'],
            ['wrap' => '01', 'numbers' => '1'],
            [],
        ] as $fields) {
            $this->post('/prefs/code', $fields + ['return_to' => '/archive'])
                ->assertStatus(303)
                ->assertRedirect('/archive')
                ->assertCookieMissing('doxland_code');
        }
        $this->post('/prefs/code', ['wrap' => ['1'], 'numbers' => '1'])->assertStatus(400);
    }

    public function test_the_return_path_follows_the_language_rules(): void
    {
        foreach (['//evil.example', 'https://evil.example', '/\\evil.example', 'javascript:alert(1)', '/p/x?y=1', '/p/x#k', "/p/\x01x", str_repeat('/a', 1001), ''] as $target) {
            $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '1', 'return_to' => $target])->assertStatus(303)->assertRedirect('/');
        }
        $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '1'])->assertRedirect('/');
        $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '1', 'return_to' => '/p/Ab3dE5gH9jK1/rev/2/as/code'])->assertRedirect('/p/Ab3dE5gH9jK1/rev/2/as/code');
    }

    public function test_secure_deployments_use_the_host_prefixed_cookie_and_read_only_it(): void
    {
        config(['session.secure' => true]);
        $response = $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '1']);
        $cookie = $response->getCookie('__Host-doxland_code', false);
        $this->assertNotNull($cookie);
        $this->assertTrue($cookie->isSecure());
        $this->assertSame('/', $cookie->getPath());
        $this->assertNull($cookie->getDomain());
        $this->assertNull($response->getCookie('doxland_code', false));
        $this->assertSame('__Host-doxland_code', CodePrefs::cookieName(true));
        $this->assertSame('doxland_code', CodePrefs::cookieName(false));
    }

    public function test_the_preference_is_rate_limited_per_address(): void
    {
        for ($i = 0; $i < 30; $i++) {
            $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '1'])->assertStatus(303);
        }
        $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '1'])->assertStatus(429)->assertHeader('Retry-After');
        $this->call('POST', '/prefs/code', ['wrap' => '1', 'numbers' => '1'], [], [], ['REMOTE_ADDR' => '203.0.113.9'])->assertStatus(303);
    }

    public function test_the_preference_needs_a_csrf_token_and_a_post(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $this->post('/prefs/code', ['wrap' => '1', 'numbers' => '1'])->assertStatus(419);
        $this->get('/prefs/code')->assertNotFound();
    }

    public function test_cookie_values_parse_strictly(): void
    {
        $this->assertSame('w1n0', CodePrefs::parse('w1n0')->value());
        foreach (['w2n1', 'W1N0', 'w1n0 ', ' w1n0', 'w1n', 'n1w0', 'w1n01', '', null, 1, ['w1n0']] as $forged) {
            $prefs = CodePrefs::parse($forged);
            $this->assertFalse($prefs->wrap);
            $this->assertTrue($prefs->numbers);
        }
        $this->assertSame('w0n1', CodePrefs::defaults()->value());
    }
}
