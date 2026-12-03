<?php

declare(strict_types=1);

use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Facades\Crypt;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Hash;
use Illuminate\Support\Str;

const SEED_ACCOUNT_AGE_DAYS = 30;

const ACCOUNTS = [
    ['key' => 'ADMIN', 'username' => 'qa_admin', 'role' => 'admin', 'locale' => 'en', 'totp' => true],
    ['key' => 'MODERATOR', 'username' => 'qa_moderator', 'role' => 'moderator', 'locale' => 'tr', 'totp' => true],
    ['key' => 'USER_1', 'username' => 'ayla_dev', 'role' => 'user', 'locale' => 'tr', 'totp' => false],
    ['key' => 'USER_2', 'username' => 'deniz_ops', 'role' => 'user', 'locale' => 'tr', 'totp' => false],
    ['key' => 'USER_3', 'username' => 'mert_codes', 'role' => 'user', 'locale' => 'en', 'totp' => false],
    ['key' => 'USER_4', 'username' => 'zoe_writes', 'role' => 'user', 'locale' => 'en', 'totp' => false],
];

function fail(string $message): never
{
    fwrite(STDERR, 'seed: '.$message."\n");
    exit(1);
}

function randomPassword(int $length): string
{
    $alphabet = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789';
    $max = strlen($alphabet) - 1;
    $out = '';
    for ($i = 0; $i < $length; $i++) {
        $out .= $alphabet[random_int(0, $max)];
    }

    return $out;
}

function base32(string $bytes): string
{
    $alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';
    $bits = '';
    foreach (str_split($bytes) as $byte) {
        $bits .= str_pad(decbin(ord($byte)), 8, '0', STR_PAD_LEFT);
    }
    $out = '';
    foreach (str_split($bits, 5) as $chunk) {
        $out .= $alphabet[(int) bindec(str_pad($chunk, 5, '0'))];
    }

    return $out;
}

if ($argc !== 3) {
    fail('usage: accounts.php <web dir> <credentials file>');
}
$webDir = $argv[1];
$credentialsFile = $argv[2];

require $webDir.'/vendor/autoload.php';
$app = require $webDir.'/bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

if (file_exists($credentialsFile)) {
    $existing = [];
    foreach (ACCOUNTS as $account) {
        $row = DB::table('users')->where('username', $account['username'])->first(['id', 'username', 'role']);
        if ($row === null) {
            fail('credentials file exists but account '.$account['username'].' is missing; reset the stack');
        }
        $existing[] = ['id' => (string) $row->id, 'username' => (string) $row->username, 'role' => (string) $row->role];
    }
    echo json_encode(['accounts' => $existing], JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES)."\n";
    exit(0);
}

umask(0077);
$handle = @fopen($credentialsFile, 'x');
if ($handle === false) {
    fail('credentials file cannot be created');
}

$lines = [];
$created = [];
try {
    DB::transaction(function () use (&$lines, &$created): void {
        foreach (ACCOUNTS as $account) {
            if (DB::table('users')->where('username', $account['username'])->exists()) {
                throw new RuntimeException('account '.$account['username'].' already exists');
            }
            $id = (string) Str::uuid7();
            $password = randomPassword(24);
            DB::table('users')->insert([
                'id' => $id,
                'username' => $account['username'],
                'password' => Hash::make($password),
                'role' => $account['role'],
                'locale' => $account['locale'],
                'created_at' => now()->subDays(SEED_ACCOUNT_AGE_DAYS),
            ]);
            $prefix = 'DOXLAND_QA_'.$account['key'].'_';
            $lines[] = $prefix.'USERNAME='.$account['username'];
            $lines[] = $prefix.'PASSWORD='.$password;
            $lines[] = $prefix.'ROLE='.$account['role'];
            if ($account['totp']) {
                $secret = base32(random_bytes(20));
                DB::table('user_totp')->insert([
                    'user_id' => $id,
                    'secret_encrypted' => Crypt::encryptString($secret),
                    'confirmed_at' => now(),
                ]);
                $lines[] = $prefix.'TOTP_SECRET='.$secret;
                $lines[] = $prefix.'OTPAUTH=otpauth://totp/doxland:'.$account['username'].'?secret='.$secret.'&issuer=doxland&algorithm=SHA1&digits=6&period=30';
            }
            $created[] = ['id' => $id, 'username' => $account['username'], 'role' => $account['role']];
        }
    });
} catch (Throwable $e) {
    fclose($handle);
    unlink($credentialsFile);
    fail('account seeding failed: '.$e::class);
}

if (fwrite($handle, implode("\n", $lines)."\n") === false || ! fclose($handle)) {
    fail('cannot write the credentials file');
}
chmod($credentialsFile, 0600);

echo json_encode(['accounts' => $created], JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES)."\n";
