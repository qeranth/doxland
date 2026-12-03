@use('App\View\Format')
@props(['code', 'times' => 1])
@if (is_string($code) && preg_match('/\A[a-z][a-z0-9_]{1,31}\z/', $code) === 1)
<span @class(['badge', 'badge-winner' => $code === 'contest_winner']) title="{{ __('community.badges.'.$code.'.rule') }}">{{ '{' }}{{ __('community.badges.'.$code.'.name') }}@if (is_int($times) && $times > 1) ×{{ Format::number($times) }}@endif{{ '}' }}</span>
@endif
