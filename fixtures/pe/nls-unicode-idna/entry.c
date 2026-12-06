// SPDX-License-Identifier: GPL-3.0-or-later
// Original freestanding Win64 witness. All text and time expectations are
// hand-authored known answers from Unicode, RFC 3492 and public Win32 rules.
typedef unsigned int u32;
typedef unsigned short u16;
typedef unsigned char u8;
typedef unsigned long long u64;
#define IMPORT __declspec(dllimport)
#define CHECK(c) do { if (!(c)) ExitProcess(__LINE__); } while (0)
#define COUNT(a) (sizeof(a)/sizeof((a)[0]))

typedef struct {u16 year,month,weekday,day,hour,minute,second,millis;} SYSTEMTIME;
typedef struct {
    int bias;
    u16 standard_name[32];
    SYSTEMTIME standard_date;
    int standard_bias;
    u16 daylight_name[32];
    SYSTEMTIME daylight_date;
    int daylight_bias;
} TZI;
typedef struct {TZI tzi; u16 key[128]; u8 disabled;} DTZI;
typedef struct {u32 digits,leading,grouping; const u16 *decimal,*thousand;u32 negative;} NUMBERFMT;
typedef struct {u32 digits,leading,grouping; const u16 *decimal,*thousand;u32 negative,positive;const u16 *symbol;} CURRENCYFMT;
_Static_assert(sizeof(TZI)==172,"TIME_ZONE_INFORMATION");
_Static_assert(sizeof(DTZI)==432,"DYNAMIC_TIME_ZONE_INFORMATION");
_Static_assert(sizeof(NUMBERFMT)==40,"NUMBERFMTW");
_Static_assert(sizeof(CURRENCYFMT)==48,"CURRENCYFMTW");

IMPORT __declspec(noreturn) void ExitProcess(u32);
IMPORT u32 GetLastError(void);
IMPORT void *GetModuleHandleW(const u16 *);
IMPORT void *GetProcAddress(void *,const char *);
IMPORT int NormalizeString(int,const u16 *,int,u16 *,int);
IMPORT int IsNormalizedString(int,const u16 *,int);
IMPORT int IdnToAscii(u32,const u16 *,int,u16 *,int);
IMPORT int IdnToUnicode(u32,const u16 *,int,u16 *,int);
IMPORT int IdnToNameprepUnicode(u32,const u16 *,int,u16 *,int);
IMPORT int CompareStringEx(const u16 *,u32,const u16 *,int,const u16 *,int,void *,void *,u64);
IMPORT int CompareStringOrdinal(const u16 *,int,const u16 *,int,int);
IMPORT int LCMapStringEx(const u16 *,u32,const u16 *,int,u16 *,int,void *,void *,u64);
IMPORT int FoldStringW(u32,const u16 *,int,u16 *,int);
IMPORT int GetStringTypeW(u32,const u16 *,int,u16 *);
IMPORT u32 LocaleNameToLCID(const u16 *,u32);
IMPORT int LCIDToLocaleName(u32,u16 *,int,u32);
IMPORT int ResolveLocaleName(const u16 *,u16 *,int);
IMPORT int IsValidLocaleName(const u16 *);
IMPORT int GetLocaleInfoEx(const u16 *,u32,u16 *,int);
IMPORT int GetNumberFormatEx(const u16 *,u32,const u16 *,const NUMBERFMT *,u16 *,int);
IMPORT int GetNumberFormatW(u32,u32,const u16 *,const NUMBERFMT *,u16 *,int);
IMPORT int GetCurrencyFormatEx(const u16 *,u32,const u16 *,const CURRENCYFMT *,u16 *,int);
IMPORT int GetCurrencyFormatW(u32,u32,const u16 *,const CURRENCYFMT *,u16 *,int);
IMPORT int GetDateFormatEx(const u16 *,u32,const SYSTEMTIME *,const u16 *,u16 *,int,const u16 *);
IMPORT int GetCalendarInfoEx(const u16 *,u32,const u16 *,u32,u16 *,int,u32 *);
IMPORT u32 EnumDynamicTimeZoneInformation(u32,DTZI *);
IMPORT int GetTimeZoneInformationForYear(u16,const DTZI *,TZI *);
IMPORT u32 GetTimeZoneInformation(TZI *);
IMPORT u32 GetDynamicTimeZoneInformation(DTZI *);
IMPORT int SetTimeZoneInformation(const TZI *);
IMPORT int SetDynamicTimeZoneInformation(const DTZI *);
IMPORT int SystemTimeToTzSpecificLocalTime(const TZI *,const SYSTEMTIME *,SYSTEMTIME *);
IMPORT int SystemTimeToTzSpecificLocalTimeEx(const DTZI *,const SYSTEMTIME *,SYSTEMTIME *);
IMPORT int TzSpecificLocalTimeToSystemTime(const TZI *,const SYSTEMTIME *,SYSTEMTIME *);
IMPORT int TzSpecificLocalTimeToSystemTimeEx(const DTZI *,const SYSTEMTIME *,SYSTEMTIME *);

// Clang may lower aggregate assignments to this freestanding runtime helper.
void *memcpy(void *destination, const void *source, u64 length) {
    volatile u8 *out_bytes=destination;
    const volatile u8 *in_bytes=source;
    for(u64 index=0;index<length;++index) out_bytes[index]=in_bytes[index];
    return destination;
}
static int same(const u16 *left,const u16 *right) {
    while (*left && *left==*right){++left;++right;}
    return *left==*right;
}
static int before(const u8 *a,const u8 *b) {
    while (*a && *a==*b){++a;++b;}
    return *a<*b;
}
static int time_is(const SYSTEMTIME *t,u16 y,u16 m,u16 d,u16 h,u16 min){
    return t->year==y && t->month==m && t->day==d && t->hour==h && t->minute==min && t->second==0 && t->millis==0;
}
static const u16 en[]=L"en-US",fr[]=L"fr-FR",ja[]=L"ja-JP",tr[]=L"tr-TR";
static u16 out[128];
static DTZI pacific,sydney,initial;
static TZI rule;
static SYSTEMTIME local,universal;

static void normalization(void){
    typedef int (*Normalizer)(int,const u16 *,int,u16 *,int);
    typedef int (*Idn)(u32,const u16 *,int,u16 *,int);
    CHECK(NormalizeString(1,L"e\u0301",-1,0,0)>=2);
    CHECK(NormalizeString(1,L"e\u0301",-1,out,128)==2 && same(out,L"\u00e9"));
    CHECK(NormalizeString(2,L"\u00e9",-1,out,128)==3 && same(out,L"e\u0301"));
    CHECK(NormalizeString(5,L"\ufb01",-1,out,128)==3 && same(out,L"fi"));
    CHECK(NormalizeString(6,L"\ufb01\u00e9",-1,out,128)==5 && same(out,L"fie\u0301"));
    CHECK(NormalizeString(1,L"\u1100\u1161",-1,out,128)==2 && same(out,L"\uac00"));
    CHECK(IsNormalizedString(1,L"\u00e9",-1));
    CHECK(!IsNormalizedString(1,L"e\u0301",-1));
    const u16 bad[]={0xd800,0};
    CHECK(NormalizeString(1,bad,-1,out,128)==0 && GetLastError()==1113);
    CHECK(!IsNormalizedString(1,bad,-1) && GetLastError()==1113);
    const u16 bad_later[]={L'a',0xd800,0};
    CHECK(NormalizeString(1,bad_later,-1,out,128)==-1 && GetLastError()==1113);
    out[0]=0x1234;out[1]=0x5678;
    CHECK(NormalizeString(2,L"\u00e9",-1,out,1)==-3 && GetLastError()==122);
    CHECK(out[0]==0x1234 && out[1]==0x5678);
    CHECK(NormalizeString(1,L"e\u0301",2,out,1)==1 && out[0]==0x00e9 && out[1]==0x5678);
    CHECK(IdnToAscii(2,L"b\u00fccher.de",-1,out,128)==17 && same(out,L"xn--bcher-kva.de"));
    CHECK(IdnToAscii(2,L"b\u00fccher.de",-1,0,0)==17);
    out[16]=0x5678;
    CHECK(IdnToAscii(2,L"b\u00fccher.de",9,out,16)==16 && out[16]==0x5678);
    static const u16 encoded[]=L"xn--bcher-kva.de";
    for (u32 i=0;i<16;++i) CHECK(out[i]==encoded[i]);
    out[9]=0x5678;
    CHECK(IdnToUnicode(2,encoded,16,out,9)==9 && out[9]==0x5678);
    static const u16 decoded[]=L"b\u00fccher.de";
    for (u32 i=0;i<9;++i) CHECK(out[i]==decoded[i]);
    CHECK(IdnToAscii(0x80000000,L"example",-1,out,128)==0 && GetLastError()==1004);
    CHECK(IdnToUnicode(2,L"xn--bcher-kva.de",-1,out,128)==10 && same(out,L"b\u00fccher.de"));
    CHECK(IdnToNameprepUnicode(2,L"B\u00dcCHER.de",-1,out,128)==10 && same(out,L"b\u00fccher.de"));
    CHECK(IdnToAscii(2,L"\u4f8b\u3048.jp",-1,out,128)==15 && same(out,L"xn--r8jz45g.jp"));
    CHECK(IdnToAscii(2,L"\U0001f600.example",-1,out,128)==0 && GetLastError()==123);
    CHECK(IdnToAscii(2,L"-bad.example",-1,out,128)==0 && GetLastError()==123);
    CHECK(IdnToUnicode(2,L"xn--.example",-1,out,128)==0 && GetLastError()==123);
    out[0]=0x1234;
    CHECK(IdnToAscii(2,L"b\u00fccher.de",-1,out,1)==0 && GetLastError()==122 && out[0]==0x1234);
    void *kernel=GetModuleHandleW(L"kernel32.dll");
    CHECK(kernel!=0);
    Normalizer norm=(Normalizer)GetProcAddress(kernel,"NormalizeString");
    Idn ascii=(Idn)GetProcAddress(kernel,"IdnToAscii");
    Idn unicode=(Idn)GetProcAddress(kernel,"IdnToUnicode");
    CHECK(norm && ascii && unicode);
    CHECK(norm(1,L"e\u0301",-1,out,128)==2 && same(out,L"\u00e9"));
    CHECK(ascii(2,L"b\u00fccher.de",-1,out,128)==17 && same(out,L"xn--bcher-kva.de"));
    CHECK(unicode(2,L"xn--bcher-kva.de",-1,out,128)==10 && same(out,L"b\u00fccher.de"));
}
static void collation(void){
    CHECK(CompareStringEx(fr,2,L"cote",-1,L"c\u00f4te",-1,0,0,0)==2);
    CHECK(CompareStringEx(tr,0x10,L"I",-1,L"\u0131",-1,0,0,0)==2);
    CHECK(CompareStringEx(fr,8,L"item2",-1,L"item10",-1,0,0,0)==1);
    CHECK(CompareStringOrdinal(L"ABC",-1,L"abc",-1,1)==2);
    u16 key_a[128],key_b[128];
    int a=LCMapStringEx(fr,0x408,L"item2",-1,key_a,sizeof(key_a),0,0,0);
    int b=LCMapStringEx(fr,0x408,L"item10",-1,key_b,sizeof(key_b),0,0,0);
    CHECK(a>0 && b>0 && before((const u8 *)key_a,(const u8 *)key_b));
    CHECK(LCMapStringEx(ja,0x100000,L"\u30ab",-1,out,128,0,0,0)==2 && same(out,L"\u304b"));
    CHECK(LCMapStringEx(ja,0x200000,L"\u304b",-1,out,128,0,0,0)==2 && same(out,L"\u30ab"));
    CHECK(LCMapStringEx(ja,0x400000,L"\uff21",-1,out,128,0,0,0)==2 && same(out,L"A"));
    CHECK(GetStringTypeW(1,L"A5",2,out) && (out[0]&0x101)==0x101 && (out[1]&4));
    CHECK(GetStringTypeW(2,L"A\u05d0",2,out) && out[0]==1 && out[1]==2);
    CHECK(GetStringTypeW(3,L"\u304b\u30ab\u4e2d",3,out) && (out[0]&0x20) && (out[1]&0x10) && (out[2]&0x100));
    CHECK(FoldStringW(0x20,L"e\u0301",-1,out,128)==2 && same(out,L"\u00e9"));
    CHECK(FoldStringW(0x40,L"\u00e9",-1,out,128)==3 && same(out,L"e\u0301"));
    CHECK(LCMapStringEx(ja,0xc00000,L"A",-1,out,128,0,0,0)==0 && GetLastError()==1004);
    CHECK(CompareStringEx(L"bad-locale",0,L"a",-1,L"b",-1,0,0,0)==0 && GetLastError()==87);
    const u16 invalid[]={0xdfff,0};
    CHECK(GetStringTypeW(1,invalid,1,out)==0 && GetLastError()==1113);
}
static void locales(void){
    u32 value=0;
    CHECK(LocaleNameToLCID(fr,0)==0x40c);
    CHECK(LocaleNameToLCID(L"en",0x08000000)==9);
    CHECK(LCIDToLocaleName(0x411,out,128,0)==6 && same(out,ja));
    CHECK(ResolveLocaleName(L"fr",out,128)==6 && same(out,fr));
    CHECK(IsValidLocaleName(L"de-DE") && !IsValidLocaleName(L"bad-locale"));
    CHECK(GetLocaleInfoEx(en,0x0e,out,128)==2 && same(out,L"."));
    CHECK(GetLocaleInfoEx(fr,0x0e,out,128)==2 && same(out,L","));
    CHECK(GetLocaleInfoEx(ja,0x20001004,(u16 *)&value,2)==2 && value==932);
    CHECK(GetLocaleInfoEx(fr,0x2000100c,(u16 *)&value,2)==2 && value==0);
    CHECK(GetLocaleInfoEx(ja,0x38,out,128)==3 && same(out,L"1\u6708"));
    CHECK(GetNumberFormatEx(en,0,L"999.995",0,0,0)==9);
    CHECK(GetNumberFormatEx(en,0,L"999.995",0,out,128)==9 && same(out,L"1,000.00"));
    CHECK(GetNumberFormatEx(fr,0,L"1234.5",0,out,128)==9 && same(out,L"1\u202f234,50"));
    NUMBERFMT fmt={2,1,32,L".",L",",1};
    CHECK(GetNumberFormatW(0x409,0,L"123456789.125",&fmt,out,128)==16 && same(out,L"12,34,56,789.13"));
    CHECK(GetCurrencyFormatEx(ja,0,L"1234",0,out,128)==7 && same(out,L"\u00a51,234"));
    CURRENCYFMT money={2,1,0,L".",L",",8,3,L"EUR"};
    CHECK(GetCurrencyFormatW(0x409,0,L"-12.5",&money,out,128)==11 && same(out,L"-12.50 EUR"));
    SYSTEMTIME date={2024,2,0,29,13,4,5,0};
    CHECK(GetDateFormatEx(fr,0,&date,0,out,128,0)==11 && same(out,L"29/02/2024"));
    CHECK(GetDateFormatEx(ja,0,&date,L"yyyy MMMM d",out,128,0)==11 && same(out,L"2024 2\u6708 29"));
    CHECK(GetCalendarInfoEx(fr,1,0,0x15,out,128,0)>0 && same(out,L"janvier"));
    out[0]=0x1234;
    CHECK(GetNumberFormatEx(en,0,L"1,234",0,out,128)==0 && GetLastError()==87 && out[0]==0x1234);
    CHECK(GetNumberFormatEx(en,0,L"1234",0,out,1)==0 && GetLastError()==122 && out[0]==0x1234);
    CHECK(GetLocaleInfoEx(L"bad-locale",0x0e,out,128)==0 && GetLastError()==87);
}
static void timezones(void){
    CHECK(GetDynamicTimeZoneInformation(&initial)==0 && same(initial.key,L"UTC"));
    unsigned found=0, count=0;
    for (u32 i=0;i<16;++i){
        DTZI zone;
        u32 status=EnumDynamicTimeZoneInformation(i,&zone);
        if(status==259){count=i;break;}
        CHECK(status==0);
        if(same(zone.key,L"Pacific Standard Time")){pacific=zone;found|=1;}
        if(same(zone.key,L"AUS Eastern Standard Time")){sydney=zone;found|=2;}
    }
    CHECK(count==7 && found==3);
    CHECK(GetTimeZoneInformationForYear(2006,&pacific,&rule) && rule.daylight_date.month==4 && rule.daylight_date.day==1);
    CHECK(GetTimeZoneInformationForYear(2024,&pacific,&rule) && rule.daylight_date.month==3 && rule.daylight_date.day==2);
    universal=(SYSTEMTIME){2024,3,0,10,9,59,0,0};
    CHECK(SystemTimeToTzSpecificLocalTime(&rule,&universal,&local) && time_is(&local,2024,3,10,1,59));
    universal.minute=0;universal.hour=10;
    CHECK(SystemTimeToTzSpecificLocalTimeEx(&pacific,&universal,&local) && time_is(&local,2024,3,10,3,0));
    local=(SYSTEMTIME){2024,3,0,10,2,30,0,0};
    CHECK(TzSpecificLocalTimeToSystemTime(&rule,&local,&universal) && time_is(&universal,2024,3,10,9,30));
    CHECK(TzSpecificLocalTimeToSystemTimeEx(&pacific,&local,&universal) && time_is(&universal,2024,3,10,10,30));
    local=(SYSTEMTIME){2024,11,0,3,1,30,0,0};
    CHECK(TzSpecificLocalTimeToSystemTime(&rule,&local,&universal) && time_is(&universal,2024,11,3,8,30));
    CHECK(TzSpecificLocalTimeToSystemTimeEx(&pacific,&local,&universal) && time_is(&universal,2024,11,3,8,30));
    universal=(SYSTEMTIME){2024,1,0,1,0,0,0,0};
    CHECK(SystemTimeToTzSpecificLocalTimeEx(&sydney,&universal,&local) && time_is(&local,2024,1,1,11,0));
    universal.month=7;
    CHECK(SystemTimeToTzSpecificLocalTimeEx(&sydney,&universal,&local) && time_is(&local,2024,7,1,10,0));
    CHECK(TzSpecificLocalTimeToSystemTimeEx(&sydney,&local,&universal) && time_is(&universal,2024,7,1,0,0));
    // NSW advances clocks on the first Sunday in October at 02:00
    // standard time and returns on the first Sunday in April at
    // 03:00 daylight time. Standard bias is UTC+10 and daylight UTC+11.
    CHECK(GetTimeZoneInformationForYear(2024,&sydney,&rule));
    universal=(SYSTEMTIME){2024,4,0,6,15,59,0,0};
    CHECK(SystemTimeToTzSpecificLocalTime(&rule,&universal,&local) && time_is(&local,2024,4,7,2,59));
    universal.hour=16;universal.minute=0;
    CHECK(SystemTimeToTzSpecificLocalTimeEx(&sydney,&universal,&local) && time_is(&local,2024,4,7,2,0));
    local=(SYSTEMTIME){2024,4,0,7,2,30,0,0};
    CHECK(TzSpecificLocalTimeToSystemTime(&rule,&local,&universal) && time_is(&universal,2024,4,6,15,30));
    CHECK(TzSpecificLocalTimeToSystemTimeEx(&sydney,&local,&universal) && time_is(&universal,2024,4,6,15,30));
    universal=(SYSTEMTIME){2024,10,0,5,15,59,0,0};
    CHECK(SystemTimeToTzSpecificLocalTime(&rule,&universal,&local) && time_is(&local,2024,10,6,1,59));
    universal.hour=16;universal.minute=0;
    CHECK(SystemTimeToTzSpecificLocalTimeEx(&sydney,&universal,&local) && time_is(&local,2024,10,6,3,0));
    local=(SYSTEMTIME){2024,10,0,6,2,30,0,0};
    CHECK(TzSpecificLocalTimeToSystemTime(&rule,&local,&universal) && time_is(&universal,2024,10,5,15,30));
    CHECK(TzSpecificLocalTimeToSystemTimeEx(&sydney,&local,&universal) && time_is(&universal,2024,10,5,16,30));
    universal=(SYSTEMTIME){2024,2,0,30,0,0,0,0};
    CHECK(!SystemTimeToTzSpecificLocalTimeEx(&pacific,&universal,&local) && GetLastError()==1901);
    CHECK(SetDynamicTimeZoneInformation(&pacific));
    CHECK(GetTimeZoneInformation(&rule)==1 && rule.bias==480);
    CHECK(SetTimeZoneInformation(&initial.tzi));
    CHECK(GetTimeZoneInformation(&rule)==0 && rule.bias==0);
}
void entry(void){
    normalization();
    collation();
    locales();
    timezones();
    ExitProcess(0);
}
