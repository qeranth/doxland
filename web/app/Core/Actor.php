<?php

declare(strict_types=1);

namespace App\Core;

use App\Models\User;
use Illuminate\Http\Request;
use InvalidArgumentException;

final readonly class Actor
{
    public const ROLES = ['user', 'moderator', 'admin'];

    public const NO_ADDRESS = '-';

    public const SERVICES = ['directory', 'sessions'];

    private const UUID = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';

    private const USERNAME = '/\A[a-z0-9_]{3,24}\z/';

    private function __construct(
        public ?string $userId,
        public ?string $role,
        public ?string $username,
        public string $clientIp,
        public ?string $service = null,
    ) {}

    public static function service(string $name): self
    {
        if (! in_array($name, self::SERVICES, true)) {
            throw new InvalidArgumentException('Unknown service actor.');
        }

        return new self(null, null, null, self::NO_ADDRESS, $name);
    }

    public static function anonymous(string $clientIp): self
    {
        return new self(null, null, null, IpAddress::canonical($clientIp));
    }

    public static function user(string $userId, string $role, string $username, string $clientIp): self
    {
        if (preg_match(self::UUID, $userId) !== 1) {
            throw new InvalidArgumentException('Invalid actor user id.');
        }
        if (! in_array($role, self::ROLES, true)) {
            throw new InvalidArgumentException('Invalid actor role.');
        }
        if (preg_match(self::USERNAME, $username) !== 1) {
            throw new InvalidArgumentException('Invalid actor username.');
        }

        return new self($userId, $role, $username, IpAddress::canonical($clientIp));
    }

    public static function fromRequest(Request $request): self
    {
        $ip = $request->ip();
        if (! is_string($ip)) {
            throw new InvalidArgumentException('The request has no client address.');
        }
        $user = $request->user();
        if ($user instanceof User) {
            return self::user($user->id, $user->role, $user->username, $ip);
        }

        return self::anonymous($ip);
    }

    public function withoutAddress(): self
    {
        return new self($this->userId, $this->role, $this->username, self::NO_ADDRESS, $this->service);
    }

    public function isAdmin(): bool
    {
        return $this->role === 'admin';
    }

    public function isUser(): bool
    {
        return $this->userId !== null;
    }

    public function isStaff(): bool
    {
        return $this->role === 'moderator' || $this->role === 'admin';
    }

    public function header(): string
    {
        if ($this->service !== null) {
            return 'service:'.$this->service;
        }
        if ($this->userId === null || $this->role === null) {
            return 'anon';
        }

        return 'user:'.$this->userId.':'.$this->role;
    }

    public function nameHeader(): string
    {
        return $this->username ?? '-';
    }
}
