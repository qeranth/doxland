<?php

declare(strict_types=1);

namespace App\Models;

use Carbon\CarbonImmutable;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Foundation\Auth\User as Authenticatable;

/**
 * @property string $id
 * @property string $username
 * @property string $password
 * @property string $role
 * @property string $locale
 * @property CarbonImmutable $created_at
 * @property CarbonImmutable $updated_at
 * @property CarbonImmutable $password_changed_at
 * @property CarbonImmutable|null $last_login_at
 * @property CarbonImmutable|null $banned_at
 * @property string|null $banned_by
 * @property string|null $ban_reason
 * @property int $auth_scheme
 * @property int $vault_v
 * @property int $ban_v
 * @property string $theme
 * @property bool $shortcuts
 * @property int $directory_version
 * @property int $directory_synced
 */
final class User extends Authenticatable
{
    use HasUuids;

    public const SCHEME_ACCOUNT_KEYS = 2;

    protected $table = 'users';

    protected $hidden = ['password', 'webauthn_handle', 'auth_verifier', 'vault_wrap_sealed', 'ban_reason_sealed', 'ban_reason'];

    protected $guarded = ['*'];

    public function getRememberTokenName(): string
    {
        return '';
    }

    public function isStaff(): bool
    {
        return $this->role === 'moderator' || $this->role === 'admin';
    }

    public function isAdmin(): bool
    {
        return $this->role === 'admin';
    }

    public function isBanned(): bool
    {
        return $this->banned_at !== null;
    }

    public function usesAccountKeys(): bool
    {
        return $this->auth_scheme === self::SCHEME_ACCOUNT_KEYS;
    }

    /** @return array<string, string> */
    protected function casts(): array
    {
        return [
            'created_at' => 'immutable_datetime',
            'updated_at' => 'immutable_datetime',
            'password_changed_at' => 'immutable_datetime',
            'last_login_at' => 'immutable_datetime',
            'banned_at' => 'immutable_datetime',
            'password' => 'hashed',
            'auth_scheme' => 'integer',
            'vault_v' => 'integer',
            'ban_v' => 'integer',
            'shortcuts' => 'boolean',
            'directory_version' => 'integer',
            'directory_synced' => 'integer',
        ];
    }
}
