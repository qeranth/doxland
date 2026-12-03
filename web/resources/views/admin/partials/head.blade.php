@php
    $counts = is_array($adminCounts ?? null) ? $adminCounts : [];
    $count = static fn (string $key): ?int => is_int($counts[$key] ?? null) && $counts[$key] >= 0 ? $counts[$key] : null;
    $queue = $count('queue') ?? array_sum(array_filter([$count('reports'), $count('flags'), $count('appeals'), $count('held'), $count('photos')], is_int(...)));
    $admin = ($isAdmin ?? false) === true;
    $section ??= null;
    $tabs = [
        'queue' => ['url' => url('/admin'), 'label' => __('admin.nav.queue'), 'count' => $queue],
        'pastes' => ['url' => route('admin.pastes'), 'label' => __('admin.nav.pastes')],
        'users' => ['url' => route('admin.users'), 'label' => __('admin.nav.users')],
        'contests' => ['url' => url('/admin/contests'), 'label' => __('admin.nav.contests'), 'count' => $count('held')],
    ];
    $more = [
        'appeals' => ['url' => route('admin.appeals'), 'label' => __('admin.nav.appeals'), 'count' => $count('appeals')],
        'reports' => ['url' => route('admin.reports'), 'label' => __('admin.nav.reports'), 'count' => $count('reports')],
        'flags' => ['url' => route('admin.flags'), 'label' => __('admin.nav.flags'), 'count' => $count('flags')],
        'collections' => ['url' => route('admin.collections'), 'label' => __('admin.nav.collections'), 'count' => $count('collections')],
        'photos' => ['url' => url('/admin/photos'), 'label' => __('admin.nav.photos'), 'count' => $count('photos')],
        'today' => ['url' => url('/admin/today'), 'label' => __('admin.nav.today')],
        'crews' => ['url' => url('/admin/crews'), 'label' => __('admin.nav.crews')],
        'groups' => ['url' => url('/admin/groups'), 'label' => __('admin.nav.groups'), 'count' => $count('groups')],
        'channel' => ['url' => url('/admin/channel'), 'label' => __('admin.nav.channel')],
        'numbers' => ['url' => url('/admin/numbers'), 'label' => __('admin.nav.numbers')],
    ];
    if ($admin) {
        $more += [
            'blocklist' => ['url' => route('admin.blocklist'), 'label' => __('admin.nav.blocklist')],
            'bans' => ['url' => route('admin.bans'), 'label' => __('admin.nav.bans')],
            'audit' => ['url' => route('admin.audit'), 'label' => __('admin.nav.audit')],
            'jobs' => ['url' => route('admin.jobs'), 'label' => __('admin.nav.jobs')],
            'payments' => ['url' => url('/admin/payments'), 'label' => __('admin.nav.payments'), 'count' => $count('review')],
            'ranks' => ['url' => url('/admin/ranks'), 'label' => __('admin.nav.ranks')],
        ];
    }
    $tab = $section === 'dashboard' ? 'numbers' : $section;
@endphp
<div class="panel-head adm-head">
<h2>{{ __('admin.title') }}</h2>
<x-panel.tabs :label="__('admin.nav.label')" :items="$tabs" :more="$more" :current="$tab" :more-label="__('admin.nav.more')" :staff="true" />
</div>
@if ($errors->has('action'))
<x-notice type="error">{{ $errors->first('action') }}</x-notice>
@endif
