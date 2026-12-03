\set ON_ERROR_STOP on
SELECT format('ALTER ROLE doxland_core PASSWORD %L', :'core_password') \gexec
SELECT format('ALTER ROLE doxland_web PASSWORD %L', :'web_password') \gexec
SELECT format('ALTER ROLE doxland_monitor PASSWORD %L', :'monitor_password') \gexec
SELECT format('ALTER ROLE doxland_pay_owner PASSWORD %L', :'pay_owner_password') \gexec
SELECT format('ALTER ROLE doxland_pay PASSWORD %L', :'pay_password') \gexec
SELECT format('ALTER ROLE doxland_tg_owner PASSWORD %L', :'tg_owner_password') \gexec
SELECT format('ALTER ROLE doxland_tg PASSWORD %L', :'tg_password') \gexec
SELECT format('ALTER ROLE doxland_core_owner PASSWORD %L', :'core_owner_password') \gexec
SELECT format('ALTER ROLE doxland_web_owner PASSWORD %L', :'web_owner_password') \gexec
