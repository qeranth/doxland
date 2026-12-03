<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\LoginOutcome;
use App\Auth\TwoFactorState;
use App\Core\Admin\Data\Ban;
use App\Core\Admin\Data\BlockedHash;
use App\Core\Admin\Data\Flag;
use App\Core\Admin\Data\Job;
use App\Core\Admin\Data\Report;
use App\Core\Data\Appeal;
use App\Core\Data\BulkResult;
use App\Core\Data\ChannelState;
use App\Core\Data\Collection;
use App\Core\Data\PasteMeta;
use App\Core\Data\Profile;
use App\Core\Data\Revision;
use App\Core\Data\SocialCodes;
use App\Http\Controllers\Account\DeleteAccountController;
use App\Http\Controllers\Admin\PasteController;
use App\Http\Controllers\Admin\UserController;
use App\Pay\Data\Chains;
use App\Pay\Data\PayAccount;
use App\Pay\Data\PayAdminTransfer;
use App\Pay\Data\PayClaim;
use App\Pay\Data\PayCreditEntry;
use App\Pay\Data\PayGrant;
use App\Pay\Data\PayLedgerTxn;
use App\Pay\Data\PayNetwork;
use App\Pay\Data\PayNetworkAddress;
use App\Pay\Data\PayOracleAsset;
use App\Pay\Data\PayOrder;
use App\Pay\Data\PayOrderStars;
use App\Pay\Data\PayOverview;
use App\Pay\Data\PayPricePreview;
use App\Pay\Data\PayReviewItem;
use App\Pay\Data\PayReviewSuggestion;
use App\Pay\Data\PayStarsPayment;
use App\Pay\Data\PayStarsRefund;
use App\Pay\Data\PayWatcherEndpoint;
use App\Support\Internal\ServiceAuditEntry;
use App\Telegram\Data\TgAnnouncement;
use App\Telegram\Data\TgLink;
use App\View\AdminPhotos;
use App\View\Groups;
use App\View\Panel\Badges;
use App\View\Panel\ContestThemes;
use App\View\Panel\InboxLine;
use App\View\Panel\NotificationTypes;
use App\View\Theme;
use Illuminate\Support\Facades\File;
use Illuminate\Translation\Translator;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\TestCase;

final class LangKeysTest extends TestCase
{
    private const LOCALES = ['en', 'tr'];

    /** @return iterable<string, array{string}> */
    public static function locales(): iterable
    {
        foreach (self::LOCALES as $locale) {
            yield $locale => [$locale];
        }
    }

    #[DataProvider('locales')]
    public function test_every_literal_key_in_the_panel_views_exists(string $locale): void
    {
        $keys = $this->literalKeys();
        $this->assertGreaterThan(200, count($keys['plain']) + count($keys['choice']));
        foreach ($keys['plain'] as $key) {
            $this->assertTrue($this->translator()->hasForLocale($key, $locale), $locale.' lacks '.$key);
        }
        foreach ($keys['choice'] as $key) {
            $line = $this->translator()->get($key, [], $locale, false);
            $this->assertIsString($line, $key);
            $this->assertCount(2, explode('|', $line), $locale.' '.$key.' needs the one and other forms');
        }
    }

    #[DataProvider('locales')]
    public function test_every_key_the_panel_builds_from_data_exists(string $locale): void
    {
        $covered = [];
        foreach ($this->dynamicKeys() as $prefix => $values) {
            $covered[] = $prefix;
            foreach ($values as $value) {
                $this->assertTrue($this->translator()->hasForLocale($prefix.$value, $locale), $locale.' lacks '.$prefix.$value);
            }
        }
        foreach ($this->dynamicPrefixes() as $prefix) {
            $this->assertContains($prefix, $covered, 'the views build keys from '.$prefix.' without a test');
        }
    }

    #[DataProvider('locales')]
    public function test_messages_read_without_plural_selection_have_a_single_form(string $locale): void
    {
        $choice = $this->literalKeys()['choice'];
        foreach (['account', 'admin', 'community'] as $group) {
            $lines = $this->translator()->get($group, [], $locale, false);
            $this->assertIsArray($lines);
            foreach ($this->flatten($lines, $group) as $key => $line) {
                if (! in_array($key, $choice, true)) {
                    $this->assertStringNotContainsString('|', $line, $locale.' '.$key);
                }
                $this->assertDoesNotMatchRegularExpression('#<[a-z/]|&[a-z]+;#i', $line, $locale.' '.$key);
            }
        }
    }

    /** @return array{plain: list<string>, choice: list<string>} */
    private function literalKeys(): array
    {
        $plain = [];
        $choice = [];
        foreach ($this->views() as $source) {
            preg_match_all("#(?:(?<!_)__|Format::rich|Text::get)\\('((?:account|admin|community)\\.[a-z0-9_.]+)'(?=[,)])#", $source, $plainMatches);
            preg_match_all("#\\['((?:account|admin|community)\\.[a-z0-9_.]+[a-z0-9_])', '((?:account|admin|community)\\.[a-z0-9_.]+[a-z0-9_])'\\]#", $source, $pairMatches);
            preg_match_all("#(?:trans_choice|Text::choice)\\('((?:account|admin|community)\\.[a-z0-9_.]+)'#", $source, $choiceMatches);
            $plain = array_merge($plain, $plainMatches[1], $pairMatches[1], $pairMatches[2]);
            $choice = array_merge($choice, $choiceMatches[1]);
        }
        $choice = [...$choice, ...array_map(static fn (string $type): string => 'community.inbox.types.'.$type, InboxLine::PLURAL)];
        $plain = array_diff($plain, $choice);

        return ['plain' => array_values(array_unique($plain)), 'choice' => array_values(array_unique($choice))];
    }

    /** @return list<string> */
    private function dynamicPrefixes(): array
    {
        $prefixes = [];
        foreach ($this->views() as $source) {
            preg_match_all("#'((?:account|admin|community)\\.[a-z0-9_.]+(?:\\.|_))'\\.#", $source, $matches);
            $prefixes = array_merge($prefixes, $matches[1]);
        }

        return array_values(array_unique($prefixes));
    }

    /** @return array<string, list<string>> */
    private function dynamicKeys(): array
    {
        $states = ['dead', 'queued', 'running'];

        return [
            'account.overview.security_2fa.' => array_map(static fn (TwoFactorState $state): string => $state->value, TwoFactorState::cases()),
            'account.overview.security_2fa_action.' => array_map(static fn (TwoFactorState $state): string => $state->value, TwoFactorState::cases()),
            'account.pastes.who.' => PasteMeta::VISIBILITIES,
            'account.pastes.states.' => ['hidden', 'removed', 'deleted'],
            'account.profile.themes.' => Theme::ALL,
            'community.settings.rows.' => NotificationTypes::ALL,
            'community.inbox.types.' => InboxLine::KEYS,
            'community.contest.themes.' => ContestThemes::ALL,
            'community.contest.states.' => SocialCodes::CONTEST_STATES,
            'community.contest.entry_states.' => SocialCodes::ENTRY_STATES,
            'community.contest.cannot_enter.' => [...SocialCodes::NOT_ELIGIBLE, 'limit'],
            'community.contest.cannot_vote.' => [...SocialCodes::NOT_ELIGIBLE, 'own', 'limit'],
            'community.badges.' => [...array_map(static fn (string $code): string => $code.'.name', Badges::ALL), ...array_map(static fn (string $code): string => $code.'.rule', Badges::ALL)],
            'admin.contests.states.' => SocialCodes::CONTEST_STATES,
            'admin.contests.entry_states.' => SocialCodes::ENTRY_STATES,
            'admin.queue.appeal_against.' => Appeal::AGAINST,
            'admin.queue.kinds.' => ['report', 'flag', 'appeal', 'vote'],
            'admin.reports.targets.' => ['all', 'paste', 'comment', 'collection', 'user'],
            'account.delete.' => ['blocked_staff', 'blocked_history', DeleteAccountController::PAYMENT_PENDING],
            'account.rank.credit_kinds.' => PayCreditEntry::KINDS,
            'account.rank.grant_kinds.' => PayGrant::KINDS,
            'account.rank.order_states.' => PayOrder::STATES,
            'account.rank.revoke_kinds.' => PayGrant::REVOKE_KINDS,
            'account.showcase.bio_states.' => Profile::BIO_STATES,
            'account.showcase.bio_state_hints.' => ['pending', 'held', 'hidden'],
            'account.telegram.handle_states.' => ['shown', 'hidden', 'no_username', 'unconfirmed'],
            'account.telegram.handle_hints.' => ['no_username', 'unconfirmed'],
            'account.telegram.methods.' => TgLink::METHODS,
            'account.profile.roles.' => UserController::ROLES,
            'account.two_factor.state.' => array_map(static fn (TwoFactorState $state): string => $state->value, TwoFactorState::cases()),
            'admin.dashboard.' => ['queues', 'moderation', 'content', 'people'],
            'admin.audit.chain_' => ['web', 'core', 'pay', 'tg'],
            'admin.audit.actor_types.' => array_values(array_unique([...ServiceAuditEntry::PAY_ACTORS, ...ServiceAuditEntry::TG_ACTORS])),
            'admin.channel.states.' => TgAnnouncement::STATES,
            'admin.channel.reasons.' => TgAnnouncement::REASONS,
            'admin.pastes.channel.verdicts.' => ChannelState::VERDICTS,
            'admin.payments.bot.modes.' => ['polling', 'webhook'],
            'admin.payments.claim_outcomes.' => PayClaim::OUTCOMES,
            'admin.payments.effects.' => PayReviewItem::ACTIONS,
            'admin.payments.endpoint_states.' => PayWatcherEndpoint::STATES,
            'admin.payments.health.targets.' => ['core', 'tgbot'],
            'admin.payments.ledger.kinds.' => PayLedgerTxn::KINDS,
            'admin.payments.matches.' => PayAdminTransfer::MATCHES,
            'admin.payments.methods.' => PayOrder::METHODS,
            'admin.payments.nav.' => ['overview', 'health', 'review', 'orders', 'transfers', 'stars', 'ledger', 'prices', 'networks', 'audit'],
            'admin.payments.networks.address_states.' => PayNetworkAddress::STATES,
            'admin.payments.networks.integrity.' => PayNetworkAddress::INTEGRITY,
            'admin.payments.oracle_states.' => PayOracleAsset::STATES,
            'admin.payments.order.link_states.' => PayOrderStars::LINK_STATES,
            'admin.payments.order_states.' => PayOrder::STATES,
            'admin.payments.origins.' => PayOrder::ORIGINS,
            'admin.payments.periods.' => PayOverview::PERIODS,
            'admin.payments.prices.warnings.' => PayPricePreview::WARNINGS,
            'admin.payments.ranks.' => PayAccount::RANKS,
            'admin.payments.rescan.from_hints.' => Chains::NETWORKS,
            'admin.payments.resolutions.' => PayReviewItem::RESOLUTIONS,
            'admin.payments.review_hints.' => PayReviewItem::KINDS,
            'admin.payments.review_kinds.' => PayReviewItem::KINDS,
            'admin.payments.review_states.' => PayReviewItem::STATES,
            'admin.payments.stars.refund_kinds.' => PayStarsRefund::KINDS,
            'admin.payments.stars.refund_states.' => PayStarsRefund::STATES,
            'admin.payments.stars_states.' => PayStarsPayment::STATES,
            'admin.payments.suggestion_matches.' => PayReviewSuggestion::MATCHES,
            'admin.payments.switch_states.' => ['on', 'off'],
            'admin.payments.watcher_states.' => PayNetwork::STATES,
            'admin.bans.kinds.' => Ban::KINDS,
            'admin.blocklist.kinds.' => BlockedHash::KINDS,
            'admin.flags.severities.' => Flag::SEVERITIES,
            'admin.flags.statuses.' => Flag::STATUSES,
            'admin.flags.types.' => Flag::TYPES,
            'admin.jobs.errors.' => Job::ERRORS,
            'admin.jobs.none_' => $states,
            'admin.jobs.states.' => $states,
            'admin.jobs.text_' => $states,
            'admin.pastes.expiries.' => PasteController::EXPIRIES,
            'admin.pastes.statuses.' => PasteMeta::STATUSES,
            'admin.pastes.tombstones.' => PasteMeta::TOMBSTONE_REASONS,
            'admin.pastes.marks.' => ['bio', 'pinned', 'encrypted', 'password', 'burn', 'comments_off'],
            'admin.pastes.props.' => ['bio', 'pinned', 'encrypted', 'password', 'burn', 'comments_off', 'none'],
            'admin.reports.priorities.' => ['high', 'medium', 'low'],
            'admin.reports.reasons.' => Report::REASONS,
            'admin.crews.state.' => ['active', 'hidden'],
            'admin.crews.name_state.' => ['clear', 'held'],
            'admin.groups.state.' => ['active', 'closed'],
            'community.groups.roles.' => Groups::ROLES,
            'community.groups.report_reasons.' => Groups::REPORT_REASONS,
            'community.friends.who.' => ['me', 'friends', 'everyone'],
            'admin.photos.reasons.' => AdminPhotos::REASONS,
            'community.messages.report_reasons.' => ['harassment', 'spam', 'illegal', 'other'],
            'admin.reports.statuses.' => Report::STATUSES,
            'admin.users.outcomes.' => array_map(static fn (LoginOutcome $outcome): string => $outcome->value, LoginOutcome::cases()),
            'account.appeals.against.' => Appeal::AGAINST,
            'account.appeals.statuses.' => Appeal::STATUSES,
            'admin.appeals.back.' => Appeal::STATUSES,
            'admin.appeals.none_' => Appeal::STATUSES,
            'admin.appeals.statuses.' => Appeal::STATUSES,
            'admin.bulk.actions.' => BulkResult::ACTIONS,
            'admin.bulk.codes.' => BulkResult::CODES,
            'admin.bulk.outcomes.' => BulkResult::OUTCOMES,
            'admin.collections.' => ['hide', 'restore', 'remove'],
            'admin.collections.confirm_' => ['hide', 'restore', 'remove'],
            'admin.collections.statuses.' => Collection::STATUSES,
            'admin.flags.back.' => Flag::STATUSES,
            'admin.reports.back.' => Report::STATUSES,
            'admin.revisions.removed_by.' => Revision::REMOVERS,
        ];
    }

    /** @return list<string> */
    private function views(): array
    {
        $sources = [];
        foreach (['views/account', 'views/admin', 'views/community', 'views/components/panel', 'views/user', 'views/crew'] as $area) {
            foreach (File::allFiles(resource_path($area)) as $file) {
                $sources[] = $file->getContents();
            }
        }
        foreach (File::allFiles(app_path('View/Panel')) as $file) {
            $sources[] = $file->getContents();
        }
        $this->assertNotEmpty($sources);

        return $sources;
    }

    /**
     * @param  array<array-key, mixed>  $lines
     * @return array<string, string>
     */
    private function flatten(array $lines, string $prefix): array
    {
        $flat = [];
        foreach ($lines as $key => $value) {
            if (is_array($value)) {
                $flat += $this->flatten($value, $prefix.'.'.$key);
            } elseif (is_string($value)) {
                $flat[$prefix.'.'.$key] = $value;
            }
        }

        return $flat;
    }

    private function translator(): Translator
    {
        $translator = $this->app->make('translator');
        $this->assertInstanceOf(Translator::class, $translator);

        return $translator;
    }
}
