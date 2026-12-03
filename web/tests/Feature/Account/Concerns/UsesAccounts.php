<?php

declare(strict_types=1);

namespace Tests\Feature\Account\Concerns;

use App\Auth\AccountKeys;
use App\Auth\AdminAudit;
use App\Auth\Authenticator;
use App\Auth\Base32;
use App\Auth\SessionRegistry;
use App\Auth\Text;
use App\Auth\Totp;
use App\Models\User;
use App\Seal\Purpose;
use App\Seal\Seals;
use Carbon\CarbonImmutable;
use GuzzleHttp\Promise\PromiseInterface;
use Illuminate\Contracts\Session\Session;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Str;
use Illuminate\Support\ViewErrorBag;
use Illuminate\Testing\PendingCommand;
use Tests\Support\FakesServices;

trait UsesAccounts
{
    use FakesServices;

    protected const PASSWORD = 'tangerine-orbit-7731';

    protected const CORE = 'http://127.0.0.1:21091/internal/v1';

    protected function setUpUsesAccounts(): void
    {
        $this->withoutVite();
        $this->configureServices();
        Http::preventStrayRequests();
        Http::fake(fn (Request $request): ?PromiseInterface => $this->serviceResponse($request));
    }

    protected function makeUser(string $username = 'alice_01', string $role = 'user', string $password = self::PASSWORD): User
    {
        $id = mb_strtolower((string) Str::uuid7());
        $keys = app(AccountKeys::class);
        DB::transaction(static function () use ($keys, $id, $username, $role, $password): void {
            $keys->ensureUserKey($id);
            DB::insert(
                <<<'SQL'
                    INSERT INTO users (id, username, password, role, locale, auth_scheme, auth_verifier, vault_wrap_sealed, vault_v, directory_version)
                    VALUES (?, ?, '', ?, 'en', 2, decode(?, 'hex'), decode(?, 'hex'), 1, 1)
                    SQL,
                [$id, $username, $role, bin2hex($keys->verifier($id, self::authKey($password))), bin2hex($keys->sealWrap($id, 1, self::vaultWrapBytes($password)))],
            );
        });
        $user = User::query()->find($id);
        if (! $user instanceof User) {
            $this->fail('the account was not created');
        }

        return $user;
    }

    protected function makeLegacyUser(string $username = 'alice_01', string $role = 'user', string $password = self::PASSWORD): User
    {
        $user = new User;
        $user->forceFill(['username' => $username, 'password' => $password, 'role' => $role, 'locale' => 'en', 'directory_version' => 1])->save();

        return $user->refresh();
    }

    protected static function authKey(string $password): string
    {
        return hash('sha256', 'test-account-key:'.$password, true);
    }

    protected static function proof(string $password = self::PASSWORD): string
    {
        return AccountKeys::encode(self::authKey($password));
    }

    protected static function vaultWrapBytes(string $password = self::PASSWORD): string
    {
        return AccountKeys::WRAP_MAGIC.mb_substr(hash('sha512', 'test-vault:'.$password, true), 0, 60, '8bit');
    }

    protected static function vaultWrap(string $password = self::PASSWORD): string
    {
        return AccountKeys::encode(self::vaultWrapBytes($password));
    }

    protected function enableTotp(User $user): string
    {
        $secret = Totp::generateSecret();
        DB::insert(
            "INSERT INTO user_totp (user_id, secret_sealed, secret_v, confirmed_at) VALUES (?, decode(?, 'hex'), 1, now())",
            [$user->id, bin2hex(app(Seals::class)->seal(Purpose::TotpSecret, $user->id, $user->id, 1, $secret))],
        );

        return $secret;
    }

    protected function totpCode(string $secret, int $offsetSteps = 0): string
    {
        return Totp::code((string) Base32::decode($secret), Totp::step(CarbonImmutable::now()->getTimestamp()) + $offsetSteps);
    }

    /** @return array{id: string, key: string} */
    protected function registerSession(User $user, ?CarbonImmutable $createdAt = null): array
    {
        $key = random_bytes(32);
        $created = ($createdAt ?? CarbonImmutable::now())->format('Y-m-d H:i:s.uP');
        $id = $this->dbValue(
            "INSERT INTO user_sessions (user_id, key_hash, created_at, last_seen_at) VALUES (?, decode(?, 'hex'), ?, ?) RETURNING id::text AS id",
            [$user->id, hash('sha256', $key), $created, $created],
        );

        return ['id' => is_string($id) ? $id : '', 'key' => bin2hex($key)];
    }

    protected function signIn(User $user, bool $secondFactor = true, bool $fresh = true, ?CarbonImmutable $createdAt = null): string
    {
        $session = $this->registerSession($user, $createdAt);
        $data = [SessionRegistry::KEY => $session['key']];
        if ($fresh) {
            $data[Authenticator::REAUTH_AT] = CarbonImmutable::now()->getTimestamp();
        }
        if ($secondFactor) {
            $data[Authenticator::SECOND_FACTOR_AT] = CarbonImmutable::now()->getTimestamp();
        }
        $this->withSession($data)->actingAs($user);

        return $session['id'];
    }

    protected function staff(string $role = 'moderator', string $username = 'mod_one'): User
    {
        $user = $this->makeUser($username, $role);
        $this->enableTotp($user);

        return $user;
    }

    protected function sessionState(string $id): string
    {
        $revoked = DB::selectOne('SELECT revoked_at IS NOT NULL AS revoked FROM user_sessions WHERE id = ?', [$id]);
        if (! is_object($revoked)) {
            return 'missing';
        }

        return ($revoked->revoked ?? null) === true ? 'revoked' : 'active';
    }

    /**
     * @param  list<string|int|null>  $bindings
     *
     * @phpstan-impure
     */
    protected function dbValue(string $sql, array $bindings = []): string|int|bool|null
    {
        $row = DB::selectOne($sql, $bindings);
        $values = is_object($row) ? array_values(get_object_vars($row)) : [];
        $value = $values[0] ?? null;

        return is_string($value) || is_int($value) || is_bool($value) ? $value : null;
    }

    /**
     * @param  list<string|int|null>  $bindings
     * @return list<string>
     */
    protected function dbColumn(string $sql, array $bindings = []): array
    {
        $out = [];
        foreach (DB::select($sql, $bindings) as $row) {
            $values = is_object($row) ? array_values(get_object_vars($row)) : [];
            $out[] = is_scalar($values[0] ?? null) ? (string) $values[0] : '';
        }

        return $out;
    }

    /** @return list<string> */
    protected function auditActions(): array
    {
        return $this->dbColumn('SELECT action FROM admin_audit ORDER BY seq');
    }

    /** @return array<array-key, mixed> */
    protected function auditDetails(): array
    {
        $items = app(AdminAudit::class)->page(null)['items'];
        $first = $items === [] ? null : $items[count($items) - 1];

        return $first === null ? [] : $first->details;
    }

    /** @param array<string, string|int> $replace */
    protected function t(string $key, array $replace = []): string
    {
        return Text::get($key, $replace);
    }

    /** @param array<string, mixed> $parameters */
    protected function command(string $command, array $parameters = []): PendingCommand
    {
        $pending = $this->artisan($command, $parameters);
        if (! $pending instanceof PendingCommand) {
            $this->fail('the command did not return a pending command');
        }

        return $pending;
    }

    protected function currentSessionId(): string
    {
        return $this->app->make(Session::class)->getId();
    }

    protected function errorFor(string $key): ?string
    {
        $errors = session('errors');
        if ($errors instanceof ViewErrorBag) {
            $message = $errors->first($key);

            return $message === '' ? null : $message;
        }
        $bag = is_array($errors) ? ($errors['default'] ?? null) : null;
        $messages = is_array($bag) ? ($bag['messages'] ?? null) : null;
        $forKey = is_array($messages) ? ($messages[$key] ?? null) : null;
        $message = is_array($forKey) ? ($forKey[0] ?? null) : null;

        return is_string($message) ? $message : null;
    }

    protected function actorHeader(Request $request): string
    {
        return $this->headerOf($request, 'X-Doxland-Actor');
    }

    protected function headerOf(Request $request, string $name): string
    {
        $value = $request->header($name)[0] ?? '';

        return is_string($value) ? $value : '';
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function pasteJson(array $overrides = []): array
    {
        return $overrides + [
            'id' => 'Ab3dE5gH9jK1',
            'title' => 'hello world',
            'owner_id' => null,
            'owner_name' => null,
            'syntax' => 'text',
            'visibility' => 'public',
            'status' => 'active',
            'tombstone_reason' => null,
            'encrypted' => false,
            'burn_after_read' => false,
            'has_password' => false,
            'comments_enabled' => true,
            'size_bytes' => 9,
            'line_count' => 1,
            'views' => 3,
            'comment_count' => 0,
            'pinned' => false,
            'created_at' => '2026-10-31T09:00:00Z',
            'expires_at' => null,
            'status_changed_at' => null,
            'blob_hash' => str_repeat('ab', 32),
            'has_creator_ip' => true,
        ];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function reportJson(array $overrides = []): array
    {
        return $overrides + [
            'id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            'paste_id' => 'Ab3dE5gH9jK1',
            'comment_id' => null,
            'reason' => 'spam',
            'details' => 'casino links',
            'reporter_id' => null,
            'anonymous' => true,
            'status' => 'open',
            'created_at' => '2026-10-31T08:40:00Z',
            'resolved_at' => null,
            'resolved_by' => null,
            'resolution_note' => null,
        ];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function flagJson(array $overrides = []): array
    {
        return $overrides + [
            'id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            'paste_id' => 'Ab3dE5gH9jK1',
            'blob_hash' => str_repeat('ab', 32),
            'flag_type' => 'secret_leak',
            'severity' => 'high',
            'detector' => 'secret.aws_access_key',
            'summary' => 'aws access key',
            'evidence' => [['line' => 3, 'excerpt' => 'AKIA************MPLE']],
            'status' => 'open',
            'created_at' => '2026-10-31T08:41:00Z',
            'resolved_at' => null,
            'resolved_by' => null,
            'resolution_note' => null,
        ];
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    protected static function commentJson(array $overrides = []): array
    {
        return $overrides + [
            'id' => '0199a2d0-1c3d-7e5f-8a9b-0c1d2e3f4a5b',
            'paste_id' => 'Ab3dE5gH9jK1',
            'author_id' => '0199a2d0-0000-7e5f-8a9b-0c1d2e3f4a5b',
            'author_name' => 'bob_02',
            'body' => 'nice paste',
            'status' => 'visible',
            'created_at' => '2026-10-31T09:10:00Z',
        ];
    }

    /** @return array<string, int> */
    protected static function statsJson(): array
    {
        return [
            'active_pastes' => 48213,
            'pastes_last_24h' => 312,
            'hidden_pastes' => 4,
            'removed_pastes' => 2,
            'open_reports' => 12,
            'open_flags' => 4,
            'active_bans' => 1,
            'blocked_hashes' => 3,
        ];
    }
}
