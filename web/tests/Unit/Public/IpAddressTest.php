<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\Actor;
use App\Core\IpAddress;
use InvalidArgumentException;
use PHPUnit\Framework\TestCase;

final class IpAddressTest extends TestCase
{
    public function test_ip_subject_vectors(): void
    {
        $raw = file_get_contents(__DIR__.'/../../../../docs/vectors/hmac.json');
        $this->assertIsString($raw);
        $vectors = json_decode($raw, true, 64, JSON_THROW_ON_ERROR);
        $this->assertIsArray($vectors);
        $this->assertIsArray($vectors['ip_hashes']);
        foreach ($vectors['ip_hashes'] as $case) {
            $this->assertIsArray($case);
            $this->assertIsString($case['ip']);
            $this->assertSame($case['subject'], IpAddress::subject($case['ip']));
        }
    }

    public function test_canonical_forms(): void
    {
        $cases = [
            '203.0.113.7' => '203.0.113.7',
            '::ffff:198.51.100.23' => '198.51.100.23',
            '2001:DB8:0:0:0:0:0:1' => '2001:db8::1',
            '2001:db8:0:0:1:0:0:1' => '2001:db8::1:0:0:1',
            '2001:db8:0:1:0:0:0:1' => '2001:db8:0:1::1',
            '2001:db8:0:1:1:1:1:1' => '2001:db8:0:1:1:1:1:1',
            '0:0:0:0:0:0:0:0' => '::',
            '0:0:0:0:0:0:0:1' => '::1',
            'fe80:0:0:0:1:2:3:4' => 'fe80::1:2:3:4',
            '2001:0db8:0000:0000:0000:ff00:0042:8329' => '2001:db8::ff00:42:8329',
        ];
        foreach ($cases as $input => $expected) {
            $this->assertSame($expected, IpAddress::canonical($input), $input);
        }
    }

    public function test_invalid_addresses_are_rejected(): void
    {
        foreach (['', 'localhost', '1.2.3', '256.1.1.1', '01.2.3.4', 'fe80::1%eth0', ' 1.2.3.4', "1.2.3.4\n", '1.2.3.4/32', str_repeat('1', 46)] as $input) {
            $this->assertFalse(IpAddress::isValid($input), $input);
            try {
                Actor::anonymous($input);
                $this->fail('accepted '.$input);
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_service_actors_carry_no_address_or_user(): void
    {
        $actor = Actor::service('directory');
        $this->assertSame('service:directory', $actor->header());
        $this->assertSame('-', $actor->nameHeader());
        $this->assertSame(Actor::NO_ADDRESS, $actor->clientIp);
        $this->assertFalse($actor->isUser());
        $this->assertFalse($actor->isStaff());
        $this->expectException(InvalidArgumentException::class);
        Actor::service('notifier');
    }

    public function test_actor_headers_and_validation(): void
    {
        $this->assertSame('anon', Actor::anonymous('203.0.113.7')->header());
        $this->assertSame('-', Actor::anonymous('203.0.113.7')->nameHeader());
        $user = Actor::user('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'moderator', 'mod_ayse', '2001:db8::1');
        $this->assertSame('user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:moderator', $user->header());
        $this->assertSame('mod_ayse', $user->nameHeader());
        $this->assertTrue($user->isStaff());
        foreach ([['not-a-uuid', 'user', 'alice_01'], ['0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'root', 'alice_01'], ['0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'user', 'Alice']] as [$id, $role, $name]) {
            try {
                Actor::user($id, $role, $name, '203.0.113.7');
                $this->fail('accepted actor');
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }
}
