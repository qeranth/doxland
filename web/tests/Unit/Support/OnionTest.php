<?php

declare(strict_types=1);

namespace Tests\Unit\Support;

use App\Auth\Base32;
use App\Core\IpAddress;
use App\Core\MisconfiguredService;
use App\Support\Onion;
use Illuminate\Http\Request;
use Tests\TestCase;

final class OnionTest extends TestCase
{
    private const QA = 'qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion';

    private const PRODUCTION = 'doxlandyji6sncuairnf7jtasotsv2w7kh77xukacmjm2oit4ac6bbad.onion';

    private static function onionOf(string $key, string $version): string
    {
        $sum = mb_substr(hash('sha3-256', '.onion checksum'.$key.$version, true), 0, 2, '8bit');

        return mb_strtolower(Base32::encode($key.$sum.$version)).'.onion';
    }

    public function test_only_well_formed_v3_hosts_are_valid(): void
    {
        foreach ([self::QA, self::PRODUCTION, self::onionOf(str_repeat("\x07", 32), "\x03")] as $host) {
            $this->assertTrue(Onion::valid($host), $host);
        }
        $flipped = mb_substr(self::QA, 0, 20).'a'.mb_substr(self::QA, 21);
        foreach ([
            $flipped,
            mb_strtoupper(self::QA),
            mb_substr(self::QA, 0, 56).'.ONION',
            mb_substr(self::QA, 1),
            'a'.self::QA,
            self::QA.'.',
            self::QA.':80',
            'www.'.self::QA,
            mb_substr(self::QA, 0, 56),
            mb_substr(self::QA, 0, 55).'a.onion',
            mb_substr(self::QA, 0, 20).'1'.mb_substr(self::QA, 21),
            'expyuzz4wqqyqhjn.onion',
            self::onionOf(str_repeat("\x07", 32), "\x04"),
            '',
        ] as $host) {
            $this->assertFalse(Onion::valid($host), $host);
        }
    }

    public function test_the_configured_host_is_optional_and_strict(): void
    {
        foreach ([null, ''] as $off) {
            config(['doxland.onion.host' => $off]);
            $this->assertNull(Onion::host());
        }
        config(['doxland.onion.host' => self::QA]);
        $this->assertSame(self::QA, Onion::host());
        foreach ([mb_strtoupper(self::QA), self::QA.':80', 'doxland.test', 42] as $bad) {
            config(['doxland.onion.host' => $bad]);
            try {
                Onion::host();
                $this->fail('accepted '.var_export($bad, true));
            } catch (MisconfiguredService $exception) {
                $this->assertSame('DOXLAND_ONION_HOST', $exception->variable);
            }
        }
        config(['doxland.onion.host' => self::QA, 'doxland.onion.clear' => 'http://'.self::QA]);
        $this->expectException(MisconfiguredService::class);
        Onion::host();
    }

    public function test_the_clear_host_is_the_configured_authority_and_never_follows_the_request(): void
    {
        config(['doxland.onion.clear' => 'https://Doxland.Test/']);
        $this->assertSame('doxland.test', Onion::clearHost());
        config(['doxland.onion.clear' => 'http://127.0.0.1:21080', 'app.url' => 'http://'.self::QA]);
        $this->assertSame('127.0.0.1:21080', Onion::clearHost());
        config(['doxland.onion.clear' => 'https://doxland.test:443']);
        $this->assertSame('doxland.test', Onion::clearHost());
    }

    public function test_circuit_addresses(): void
    {
        foreach (['fc00:dead:beef:4dad::12:3456', 'FC00:DEAD:BEEF:4DAD::1', 'fc00:dead:beef:4dad::', 'fc00:dead:beef:4dad:0:0:ffff:ffff'] as $ip) {
            $this->assertTrue(Onion::isCircuit($ip), $ip);
        }
        foreach (['fc00:dead:beef:4dad:0:1:2:3', 'fc00:dead:beef:4dad:1::', 'fd00:dead:beef:4dad::1', '203.0.113.7', '::ffff:203.0.113.7', 'fc00:dead:beef:4dad::1%eth0', ' fc00:dead:beef:4dad::1', '', 'fc00:dead:beef:4dad::/96'] as $ip) {
            $this->assertFalse(Onion::isCircuit($ip), $ip);
        }
    }

    public function test_a_circuit_address_is_its_own_rate_limit_subject(): void
    {
        $this->assertSame('fc00:dead:beef:4dad::12:3456', IpAddress::subject('fc00:dead:beef:4dad::12:3456'));
        $this->assertSame('fc00:dead:beef:4dad::12:3456', IpAddress::subject('FC00:DEAD:BEEF:4DAD:0:0:12:3456'));
        $this->assertNotSame(IpAddress::subject('fc00:dead:beef:4dad::1:1'), IpAddress::subject('fc00:dead:beef:4dad::1:2'));
        $this->assertSame('fc00:dead:beef:4dad::', IpAddress::subject('fc00:dead:beef:4dad:0:1:2:3'));
        $this->assertSame('2001:db8:1:2::', IpAddress::subject('2001:db8:1:2:aaaa:bbbb:cccc:dddd'));
    }

    public function test_the_origin_is_read_from_the_request_attribute_only(): void
    {
        $request = Request::create('http://'.self::QA.'/');
        $this->assertFalse(Onion::via($request));
        $request->attributes->set(Onion::ATTRIBUTE, 'clearnet');
        $this->assertFalse(Onion::via($request));
        $request->attributes->set(Onion::ATTRIBUTE, Onion::ORIGIN);
        $this->assertTrue(Onion::via($request));
    }
}
