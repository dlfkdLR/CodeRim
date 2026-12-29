//! Translate known adapter captions only. Preserve service, model, workspace,
//! currency and plan names, and the original precision of formatted amounts.
use super::*;

impl App {
    pub(super) fn limit_name<'a>(&self, name: &'a str) -> &'a str {
        if !self.prefs.ko || self.paths.profile != Profile::Mac {
            return name;
        }
        match name {
            "5h" | "5 hours" => "5시간",
            "4-hour quota" => "4시간 한도",
            "5h limit" | "5-hour limit" => "5시간 한도",
            "Weekly" => "주간",
            "Daily" => "일간",
            "Today" => "오늘",
            "Last 30 days" => "최근 30일",
            "Daily limit" => "일간 한도",
            "Weekly limit" => "주간 한도",
            "Monthly limit" | "Monthly quota" => "월간 한도",
            "Monthly usage" => "월간 사용량",
            "Monthly requests" => "월간 요청",
            "Daily requests" => "일간 요청",
            "Daily tokens" => "일간 토큰",
            "Hourly tokens" => "시간당 토큰",
            "Weekly token limit" => "주간 토큰 한도",
            "Token quota" => "토큰 한도",
            "Input tokens" => "입력 토큰",
            "Output tokens" => "출력 토큰",
            "Total tokens" => "총 토큰",
            "Tokens" => "토큰",
            "Cached input" => "캐시 입력",
            "Input · this month" => "입력 · 이번 달",
            "Output · this month" => "출력 · 이번 달",
            "Cached input · this month" => "캐시 입력 · 이번 달",
            "Requests" => "요청",
            "Proxy requests" => "프록시 요청",
            "Successful requests" => "성공한 요청",
            "Failed requests" => "실패한 요청",
            "Bonus credits" => "보너스 크레딧",
            "Credit balance" | "Credits remaining" => "남은 크레딧",
            "Credits" => "크레딧",
            "Monthly credits" => "월간 크레딧",
            "Model credits" => "모델 크레딧",
            "Compute credits" => "연산 크레딧",
            "Plan credits" => "요금제 크레딧",
            "Individual credits" => "개인 크레딧",
            "Free credits" => "무료 크레딧",
            "Promotional credits" => "프로모션 크레딧",
            "Purchased credits" => "구매한 크레딧",
            "Subscription credits" => "구독 크레딧",
            "Recurring credits" => "정기 크레딧",
            "Points" => "포인트",
            "Points balance" => "남은 포인트",
            "Balance" | "Remaining balance" => "잔액",
            "Available balance" => "사용 가능한 잔액",
            "Available credit" => "사용 가능한 크레딧",
            "Current balance" => "현재 잔액",
            "Gift balance" => "증정 잔액",
            "Cash balance" => "현금 잔액",
            "Prepaid balance" => "선불 잔액",
            "Pay as you go balance" => "종량제 잔액",
            "Extra usage balance" => "추가 사용 잔액",
            "USD balance" => "USD 잔액",
            "DIEM balance" => "DIEM 잔액",
            "Account credits purchased" => "계정 구매 크레딧",
            "Account usage" => "계정 사용량",
            "Key blocked" => "키 차단 여부",
            "Key remaining" => "키 잔액",
            "Key spend" => "키 지출액",
            "Daily key spending" => "키 일간 지출액",
            "Lifetime key spending" => "키 누적 지출액",
            "Current month spend" => "이번 달 지출액",
            "API spend · this month" => "API 지출액 · 이번 달",
            "API usage" => "API 사용량",
            "Billing cycle" => "청구 주기",
            "Billing period" => "청구 기간",
            "Actual cost" => "실제 비용",
            "Approximate proxy cost" => "예상 프록시 비용",
            "Amount owed" => "미납 금액",
            "Overage" => "초과 사용량",
            "Overage charges" => "초과 요금",
            "Overage credits" => "초과 크레딧",
            "Team budget" => "팀 예산",
            "Monthly budget" => "월간 예산",
            "Personal budget" => "개인 예산",
            "Loaded models" => "로드된 모델",
            "Subscription" => "구독",
            "Gateway tokens" => "게이트웨이 토큰",
            "Gateway models" => "게이트웨이 모델",
            "Token rate · last 5 minutes" => "토큰 처리량 · 최근 5분",
            "Cache hit rate · last 5 minutes" => "캐시 적중률 · 최근 5분",
            "Lowest remaining quota" => "가장 적게 남은 한도",
            "Monthly Bedrock spending" => "Bedrock 월간 지출액",
            "Auto usage" => "자동 모드 사용량",
            "Deployment verified · model" => "배포 확인 완료 · 모델",
            "Token Plan allowance" => "Token Plan 한도",
            "Refresh credits" => "갱신 크레딧",
            "Pass bonus" => "패스 보너스",
            "AI Assistant credits" => "AI Assistant 크레딧",
            "Edit predictions" => "편집 예측",
            "Custom credits" => "사용자 지정 크레딧",
            "session" => "세션",
            "Agent 5-hour" => "에이전트 5시간",
            "Vibe monthly" => "Vibe 월간",
            "Claude input · last 14 days" => "Claude 입력 · 최근 14일",
            "Claude output · last 14 days" => "Claude 출력 · 최근 14일",
            "Claude requests · last 14 days" => "Claude 요청 · 최근 14일",
            "Request rate · last 5 minutes" => "요청 처리량 · 최근 5분",
            "Billable" => "과금 대상",
            "Subscription energy" => "구독 전력량",
            "Budget ledger" => "예산 원장",
            "Fuel packs" => "추가 토큰 팩",
            "Gateway" => "게이트웨이",
            "Mean decision time" => "평균 결정 시간",
            "Savings · 30 days" => "절감률 · 30일",
            "Saved vs highest-cost route" => "최고 비용 경로 대비 절감액",
            "5h · member" => "5시간 · 구성원",
            "premium interactions" => "프리미엄 상호작용",
            "suggestions" => "추천",
            _ => name,
        }
    }

    pub(super) fn display_amount(&self, value: &str) -> String {
        if !self.prefs.ko || self.paths.profile != Profile::Mac {
            return value.to_owned();
        }
        match value {
            "Unlimited" => return "무제한".into(),
            "Blocked" => return "차단됨".into(),
            "monthly" => return "월간".into(),
            "ok" => return "정상".into(),
            _ => {}
        }
        // Only parse numeric adapter output. User-supplied descriptions may
        // share a word with a unit but must be preserved verbatim.
        if !value.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
            return value.to_owned();
        }
        value
            .split_whitespace()
            .map(|word| match word {
                "used" => "사용",
                "remaining" | "left" => "남음",
                "allowance" => "한도",
                "credits" => "크레딧",
                "points" => "포인트",
                "hours" => "시간",
                "tokens" => "토큰",
                "tokens/min" => "토큰/분",
                "requests/min" => "요청/분",
                "hits/min" => "적중/분",
                "quota" => "한도",
                "Paid" => "유료",
                "Granted" => "지급",
                "elapsed" => "경과",
                _ => word,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}
