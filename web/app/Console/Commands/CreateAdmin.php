<?php

declare(strict_types=1);

namespace App\Console\Commands;

use App\Auth\AdminAudit;
use App\Auth\ClientIp;
use App\Auth\PasswordPolicy;
use App\Auth\SessionRegistry;
use App\Auth\Text;
use App\Auth\UsernamePolicy;
use App\Models\User;
use Illuminate\Console\Command;
use Illuminate\Support\Facades\DB;

final class CreateAdmin extends Command
{
    protected $signature = 'doxland:create-admin';

    protected $description = 'Create an admin account, or promote an existing user to admin, interactively';

    public function handle(SessionRegistry $sessions, AdminAudit $audit): int
    {
        if (! $this->input->isInteractive()) {
            $this->error('doxland:create-admin needs an interactive terminal.');

            return self::FAILURE;
        }
        $answer = $this->ask('Username');
        $username = UsernamePolicy::normalise(trim(is_string($answer) ? $answer : ''));
        if (! UsernamePolicy::isWellFormed($username)) {
            $this->error('Usernames are 3 to 24 characters of a-z, 0-9 and _.');

            return self::FAILURE;
        }
        $existing = User::query()->where('username', $username)->first();
        if ($existing instanceof User) {
            return $this->promote($existing, $sessions, $audit);
        }
        $violation = UsernamePolicy::violation($username);
        if ($violation !== null && $violation !== 'username_reserved') {
            $this->error(Text::get('account.errors.'.$violation));

            return self::FAILURE;
        }
        $password = $this->secret('Password (10 to 128 characters)');
        $confirmation = $this->secret('Repeat the password');
        $password = is_string($password) ? $password : '';
        $passwordViolation = PasswordPolicy::violation($password, $username);
        if ($passwordViolation !== null) {
            $this->error(Text::get('account.errors.'.$passwordViolation));

            return self::FAILURE;
        }
        if (! is_string($confirmation) || ! hash_equals($password, $confirmation)) {
            $this->error(Text::get('account.errors.password_mismatch'));

            return self::FAILURE;
        }
        $created = DB::transaction(static function () use ($username, $password, $audit): bool {
            UsernamePolicy::lock($username);
            if (UsernamePolicy::isTaken($username)) {
                return false;
            }
            $user = new User;
            $user->forceFill(['username' => $username, 'password' => $password, 'role' => 'admin', 'locale' => 'en', 'directory_version' => 1])->save();
            $user->refresh();
            $audit->append($user, 'admin.console.create_admin', 'user', $user->id, ['username' => $username], ClientIp::hashOf(ClientIp::CONSOLE));

            return true;
        });
        if (! $created) {
            $this->error(Text::get('account.errors.username_taken'));

            return self::FAILURE;
        }
        $this->info('Admin '.$username.' created. Sign in and set up two-factor authentication before opening /admin.');

        return self::SUCCESS;
    }

    private function promote(User $user, SessionRegistry $sessions, AdminAudit $audit): int
    {
        if ($user->isAdmin()) {
            $this->info($user->username.' is already an admin.');

            return self::SUCCESS;
        }
        if ($user->isBanned()) {
            $this->error($user->username.' is banned; lift the ban first.');

            return self::FAILURE;
        }
        if (! $this->confirm('Promote the existing user '.$user->username.' to admin?')) {
            return self::FAILURE;
        }
        $previous = $user->role;
        DB::transaction(static function () use ($user, $sessions, $audit, $previous): void {
            User::query()->whereKey($user->id)->update(['role' => 'admin']);
            $sessions->revokeAll($user->id);
            $audit->append($user, 'admin.console.promote', 'user', $user->id, ['username' => $user->username, 'from' => $previous], ClientIp::hashOf(ClientIp::CONSOLE));
        });
        $this->info($user->username.' is now an admin. Their sessions were signed out.');

        return self::SUCCESS;
    }
}
