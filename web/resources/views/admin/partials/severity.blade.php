@use('App\Core\Admin\Data\Flag')
@php
    $steps = count(Flag::SEVERITIES);
    $index = array_search($severity, Flag::SEVERITIES, true);
    $level = $index === false ? 0 : $index + 1;
    $word = $level > 0 ? __('admin.flags.severities.'.$severity) : $severity;
@endphp
<span @class(['sev', 'sev-'.$severity => $level > 0, 'tag-danger' => $level >= $steps - 1])><span class="gauge" aria-hidden="true">[{{ str_repeat('#', $level) }}{{ str_repeat('.', $steps - $level) }}]</span> @if (($bare ?? false) === true)<span class="sr-only">{{ $word }}</span>@else{{ $word }}@endif</span>
