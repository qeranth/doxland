@use('App\Core\Admin\Data\Report')
@php
    $tiers = ['illegal' => 3, 'personal_data' => 3, 'malware' => 3, 'phishing' => 3, 'harassment' => 2, 'copyright' => 2, 'spam' => 1, 'other' => 1];
    $known = in_array($reason, Report::REASONS, true);
    $level = $known ? ($tiers[$reason] ?? 1) : 1;
    $name = ['low', 'medium', 'high'][$level - 1];
@endphp
<span @class(['prio', 'prio-'.$name, 'tag-danger' => $level === 3])><span class="gauge" aria-hidden="true">[{{ str_repeat('!', $level) }}{{ str_repeat('.', 3 - $level) }}]</span><span class="sr-only">{{ __('admin.reports.priorities.'.$name) }}:</span> {{ $known ? __('admin.reports.reasons.'.$reason) : $reason }}</span>
