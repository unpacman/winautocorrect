#!/usr/bin/env python3
"""Deterministic generator for the curated Hinglish (Romanized Hindi) lexicon.

Original work (MIT OR Apache-2.0). Output: datasets/hi-Latn/ingest/variants_curated.tsv
    canonical <TAB> frequency <TAB> variant,variant,...
Principles:
  * Latin script only. Devanagari is out of scope by design.
  * Every attested spelling is a VALID word; the engine never "standardises" a user's spelling.
  * Frequencies are relative tiers (the engine only uses relative, log-normalised values).
  * Verb paradigms are generated from stems + a small irregular table, so coverage does not
    depend on hand-listing every form. Over-generation is harmless: it only means more words
    are treated as valid (conservative); it can never cause a rewrite.
"""
import re
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "datasets/hi-Latn/ingest/variants_curated.tsv"

T = {1: 400_000, 2: 150_000, 3: 60_000, 4: 20_000, 5: 6_000, 6: 2_000}

# --------------------------------------------------------------------------------------
# Headwords by tier. "canonical|variant|variant" gives explicit spelling variants.
# --------------------------------------------------------------------------------------
CORE = {
1: """
hai|he_ hain|hai tha|thaa thi|thee the|thay ho hoon|hun|hu main|mai|mein mujhe|mjhe mujhko mera|meraa meri|mairi mere
hum humein|hume|humko hamara|hamaara hamari hamare tum tumhe|tumhein|tumko tumhara|tumhaara tumhari tumhare
aap aapko aapka aapki aapke woh|wo|voh|vo yeh|ye|yah ise isko uska uski uske unka unki unke unhe|unhein usne maine|maine tumne humne
apne apna apni kya|kyaa|kia kyun|kyon|kyu|kyo kaise|kese|kaisa|kaisi kahan|kaha|kidhar kab kaun|kon kitna|kitni|kitne kis kisi koi|koyi kuch|kuchh|kch
sab|sabhi bahut|bohot|bahot|bhot|boht behad zyada|jyada|jyaada kam thoda|thodi|thode aur|or ya lekin|par|magar|parantu kyunki|kyuki|kyunke isliye|isiliye
toh|to bhi hi sirf|sirph nahi|nahin|nhi|nahi|nai|nhin na mat haan|han|haa|haan ji|jee theek|thik|theek achha|accha|acha|achchha|achaa bura barabar|barobar sahi|sahee galat
abhi ab fir|phir tab jab kal aaj parso subah|subha dopahar shaam|sham raat|raat din hafta|haftah mahina|mahine|mahinah saal|saalon
mein|me|main se ko ka ki ke ne par|pe tak liye|lie|lye sath|saath|sang bina bagair baad pehle|pahle|pehle andar|ander bahar|baahar upar|oopar neeche|niche|nichey
yahan|yaha|yahaan wahan|waha|wahaan vahan idhar udhar kahin|kahi kabhi hamesha|hmesha|hamesa jaldi|jldi dheere|dhire|dheeray
bilkul|bilkull ekdum|ekdam|ek_dum sach|saach jhooth|jhuth|jhoot kabhi_nahi pura|poora|puri|poori adha|aadha|adhi saara|sara|saari|sari
kaun_sa kaunsa kaunsi kaunse kitna_kuch jaisa|jaise|jaisi waisa|waise|waisi aisa|aise|aisi kaisa isse usse unse inse jisse
""",
2: """
bhai|bhaiya|bhaiyya bhen|behen|behan|bhn didi|dii mummy|mama|mom papa|pappa|dad|daddy beta|bete|beti baba|dada|dadi|nana|nani chacha|chachi|mama|mami|bua|fufa|phupha
dost|doston yaar|yar|yaara|yaaron dosti ladka|ladke|ladki|ladkiyan aadmi|admi|insaan|log|logon aurat|mahila bachcha|bachha|bacha|bachche|bachhe
ghar|ghr|ghar_par kaam|kam|kaamon paisa|paise|paisay|rupaye|rupay|rupees nauri|naukri job office|offcie kaam_wali school|skool college|kaalej
khana|khaana|khaya|khane roti|chapati|chapatti|phulka chawal|chaawal|rice sabzi|sabji|subzi dal|daal dahi|curd doodh|dudh|dud chai|chay|chaay paani|pani|pni
nashta|naashta|nasta lunch dinner khaana_kha mithai|meethi|meetha namak|namkeen|namkin mirchi|mirch|mircha tel|tel|ghee|ghi
phone|fone|mobile|mobail charger|chargar laptop|laptap computer|kampyutar internet|net wifi|wi_fi data recharge|recharj message|msg|mesg|massage
photo|foto|pic|pics|picture video|vdo|vid call|kol|caal missed_call number|num|nmbr whatsapp|whtsapp|watsapp|whatsap insta|instagram|instagrm
bank|bainka account|akaunt|acc card|kaard atm|a_t_m|ATM upi|gpay|paytm|phonepe cash|kesh|keş online|onlin|offline
gaadi|gadi|gari|gaari bus|bas train|rail|railway|station|stesan|stesion|stn auto|rickshaw|riksha|rikshaw taxi|cab|ola|uber bike|baik|scooter|scooty|skooti
sadak|road|rasta|raasta|rasta|rastay chowk|chauraha|gali|galli|mohalla|mohla|shehar|sheher|shahar|gaon|gaanv|gav|desh|duniya|dunia
mausam|mosam barish|barsaat|baarish dhoop|dhup garmi|garmi sardi|thand|thandi|thanda hawa|havaa
dil|dill dimaag|dimag|dimaag aankh|ankh|aankhein|ankhen haath|hath|haathon pair|pao|paon|paanv sar|sir|sirr munh|muh|muh_se baal|bal pet|pait
pyaar|pyar|pyaara|pyara|pyaari|pyari|mohabbat|ishq|ishaq pyar_se dukh|dukhi|dukhi khushi|khush|khushi|khusi gussa|gusse|gussa|gusa dar|dara|dar_lag
umeed|ummeed|umid sapna|sapne|sapnay zindagi|jindagi|zindgi|zindagee waqt|vakt|wakt|samay|samaya mauka|moka|moqa
baat|bat|baatein|baaten|baatain|batein sawal|sawaal|swaal jawab|jawaab|javab|jwab kahani|kahaani|kahaniya|kahaniyan
naam|nam|naama number sheher kaam|kam|kaam jagah|jagah|jgah|jagaha cheez|chiz|cheezein|chizein|chiz|cheeze
pehla|pahla|pehli|pahli|pehle dusra|doosra|dusri|doosri|dusre|doosre teesra|tisra|teesri|tisri chautha|chotha
ek|ik do|dho teen|tin char|chaar|char paanch|panch|paanch|panc chhe|chhah|chhe|chah|che saat|sat aath|aat|ath nau|no dus|das|dus gyarah|barah|terah|chaudah|pandrah|solah|satrah|atharah|unnis|bees|tees|chalis|pachas|saath|sattar|assi|nabbe|sau|hazaar|hazar|lakh|lac|karod|crore
""",
3: """
accha|acchha|achcha bahut_accha mast|mastt|bindaas|bindas|jhakaas|zabardast|zabardust|kamaal|kamal|badhiya|badiya|badhia|dhansu|dhasu|jabardast|solid
bakwaas|bakwas|bakvas|bekar|bekaar|faltu|falthu|ghatiya|bekaaar|vaahiyaat|wahiyat|kharab|karab|bekaar
tension|tenshan|tension_mat tension_le chill|chil|chill_kar vibe|vibes|vibez scene|scenes|scene_hai setting|settings|setting_kar timepass|time_pass|timepas jugaad|jugad|jugaadu
pagal|paagal|pagalpan|pagli|pagle deewana|diwana|deewani|diwani aashiq|ashiq|aashiqui aawara|awara|awaara
kameena|kamina|kamine|kamini saala|sala|saali|sali bewakoof|bevkoof|bewkuf|bevakoof|bewakuf|bewakoofi nalayak|nalayak|nikamma|nikamme|nikammi|nikamma
dhokha|dhoka|dhokebaaz|dhokebaz|dhokhebaaz jhagda|jhagra|jhagde|jhagde lafda|lafde|panga|pange|pangey drama|dramebaaz|dramebaz
mazaak|mazak|majak|mazaaq|majaak|maza|mazaa|majaa|maja mazedaar|mazedar|majedaar|majedar masti|mastii|masti_mazak
shukriya|shukria|shukriyaa|dhanyavad|dhanyawad|dhanyvaad|meherbani|meharbani|mehrbani maaf|maf|maafi|mafi|maaf_karo|maaf_kijiye sorry|sory|srry|sorrry
namaste|namaskar|pranam|salaam|salam|aadaab|adaab|ram_ram|jai_hind|jai_shree_ram|alvida|khuda_hafiz|allah_hafiz|tata|bye|byee|goodbye
badhai|badhaai|mubarak|mubarakho|shubh|shubhkamnayein|shubhkamnaye|shubhkamnayen|subhkamnaye|congrats|congratss|congratulations
chalo|chal|chalte|chalta|chalti|chalein|chale_jao|chaliye|chaliyega chalo_yaar
arre|are|arey|arrey|areee|oye|oyee|ohh|oho|ohho|wah|waah|wahh|wow|uff|oof|hay|haye|hai_ram|hey_ram|aiyo|aiyyo|shabash|shaabash|shabaash|bas|bass|basss
pls|plz|plss|please|pleasee|kripya|krpya|meherbani_karke|zara|jara|zra|jra|bas_karo|ruko|rukiye|ruk_jao|thehro|thahro|thehriye|ruk_ja
""",
4: """
zaroor|jarur|jaroor|zarur|zaruri|jaruri|zaroori|jaroori|zaroorat|jarurat|zarurat|zaroorat_hai
shayad|shyd|shaayad|sayad|mumkin|mumkinn|namumkin|namumkin|asambhav|sambhav|pakka|pakkaa|pukka|pakki|pakke|yakeen|yaqeen|yakin|vishwas|bharosa|bharosha
dhyan|dhyaan|dhiyan|dhyan_se|dhyan_rakhna|khayal|khyal|khyaal|khayaal|khayal_rakhna|dhyan_do|sambhal|sambhalo|sambhalna|sambhaal|sambhale
intezaar|intezar|intjaar|intzaar|intajar|ittezar|inteezar|wait|weit|waiting|baaki|baki|baqi|baakiyon|bakiyon|baaqi
jaldbaazi|jaldbazi|jaldbaaji|aaram|aram|araam|aaraam|aaraam_se|aram_se|araam_kar|araam_karo|thakan|thakaan|thakaawat|thaka|thaki|thake|thakaa
neend|nind|neendh|nend|so|soya|soyi|soye|sone|sona|sota|soti|sote|soyega|soyegi|soyenge|jaag|jaga|jagi|jage|jaagna|jagna|jaagta|jagta|jaagti|jagti|jaagte|jagte|jaagega
mehnat|mehnat|mehant|mehnati|mehenat|mehnat_karo|koshish|koshis|koshish_karo|koshishein|koshishen|himmat|himat|himmat_karo|himmatwala|himmati
zimmedari|jimmedari|jimmedaari|zimmedaari|zimmedar|jimmedar|zimedar|zimmedaar|jimedar
pareshani|pareshaani|pareshan|pareshaan|parishani|paresan|pareshani_hai|pareshan_mat_ho|pareshaan_mat_ho
madad|maddad|madat|madad_karo|madad_chahiye|sahayata|sahaayta|saath_do|sath_do|sahara|sahaara|sahare
sachchai|sachai|sachcha|sachha|saccha|sacha|sachchi|sachhi|sacchi|sachi|sachche|sachhe|sacche|sache
""",
}

# --------------------------------------------------------------------------------------
# Verb stems -> generated paradigm. (stem, tier, irregular forms or None)
# --------------------------------------------------------------------------------------
VERBS = """
kar:1 ho:1 ja:1 aa:1 de:1 le:1 dekh:1 bol:1 sun:1 soch:1 samajh:1 chal:1 ruk:2 baith:2 uth:2 kha:1 pi:2 so:2 jaag:3
padh:2 likh:2 bata:1 puch:2 rakh:1 laga:2 mil:1 mila:2 bhej:2 bula:2 dhoondh:3 dhund:3 khel:2 hans:2 ro:2 gaa:3 nach:3 sikh:2
sikha:3 dikha:2 pakad:3 chhod:2 chod:3 bhool:2 yaad:3 maang:3 mang:3 maan:2 jaan:2 pehchaan:3 pahchan:3 lau:3 laut:3 pahunch:3 pohonch:3
badal:3 bana:2 bandh:4 khol:2 utha:3 gir:3 gira:3 mar:3 maar:3 jeet:3 haar:3 jee:4 lad:3 ladh:4 bach:3 bacha:3
tod:3 jod:3 bhar:3 bhara:4 dho:3 pehen:3 pahan:3 nikal:2 nikaal:3 daal:2 dal:3 hata:3
chaah:3 chah:3 chaha:3 lag:2 pad:2 padh:2 sah:3 seh:3 kaat:3 kat:4 bech:3 bik:4 khareed:3 kharid:3 kamaa:3 kama:3
paa:3 pa:3 dikh:3 sunai:4 dikhai:4 reh:2 rah:2
""".split()
# Auxiliary/continuous markers are plain words, not stems.
AUX = {2: "raha rahi rahe rha rhi rhe rakha rakhi rakhe rakhna rehna rehta rehti rehte rahega rahegi rahenge rahunga rahungi rahoge rahogi",
       3: "aata aati aate"}

IRREG = {
 "kar": ["kiya","kiye","kiyi","kijiye","kijie","kijiyega","karein","karen","kariye","kariyega","karna","karne","karni","karke","karwa","karwana","karwao","karvao","karao","karaye","karate","karta","karti","karte","karunga","karungi","karega","karegi","karenge","karoge","karogi","karo","karu","karun","kro","krna","krta","krti","krte","krke","krunga","krungi","kregi","krega","krenge","kroge","krogi","krlo","karlo","karlena","karle","karliya","kardo","kardiya","kardena","karde","kar_do","kar_lo"],
 "ho": ["hua","hui","hue","huaa","huee","hoga","hogi","honge","hota","hoti","hote","hona","hone","honi","hoke","hokar","hoo","hoon","hun","hu","hojao","hojaye","hojayega","hojayegi","hojayenge","hogaya","hogayi","hogaye","hoja","hoga_kya","hoyega","hoyegi","hoyenge","hoye","hoi","hoti_hai","hota_hai"],
 "ja": ["gaya","gayi","gaye","gayee","gai","gae","jaa","jao","jaiye","jaaiye","jayiye","jana","jaana","jane","jaane","jani","jaani","jata","jaata","jati","jaati","jate","jaate","jaunga","jaungi","jayega","jayegi","jayenge","jaoge","jaogi","jaake","jakar","jake","jaye","jaaye","jayein","jayen","jaega","jaegi","jaenge","jayga","jaygi","jaynge","jaa_rha","ja_raha","ja_rhi","ja_rahe","jaata_hai","jata_hai"],
 "aa": ["aaya","aayi","aaye","aayee","aya","ayi","aye","aao","aaiye","aaiyega","aayiye","aana","aane","aani","aata","aati","aate","aaunga","aaungi","aayega","aayegi","aayenge","aaoge","aaogi","aake","aakar","aaja","aajao","aajaye","aajayega","aaj_aa","ayega","ayegi","ayenge","aunga","aungi","aoge","aogi","aana_hai","aata_hai","aa_raha","aa_rha","aa_rahi","aa_rhi","aa_rahe","aa_rhe"],
 "de": ["diya","diye","di","deta","deti","dete","dena","dene","deni","dunga","dungi","dega","degi","denge","doge","dogi","do","dijiye","dijie","dijiyega","dein","den","deke","dekar","dedo","dedena","dedi","dediya","dede","de_do","de_de","dena_hai","deta_hai","de_raha","de_rha","de_rahi","de_rhi","de_rahe","de_rhe"],
 "le": ["liya","liye","li","leta","leti","lete","lena","lene","leni","lunga","lungi","lega","legi","lenge","loge","logi","lo","lijiye","lijie","lijiyega","lein","len","leke","lekar","lelo","lelena","lele","leli","leliya","le_lo","le_le","lena_hai","leta_hai","le_raha","le_rha","le_rahi","le_rhi","le_rahe","le_rhe","lelun","lelu","le_aana","le_aao","le_jao","lejao","le_ja","leja","leke_aana","le_chal","lechal","lechalo"],
 "pi": ["piya","piye","pee","pio","peeo","peena","pina","peene","pine","peeta","pita","peeti","piti","peete","pite","piunga","piungi","piyega","piyegi","piyenge","piyo","piyoge","pike","pikar","pee_lo","pilo","pee_le","pile","pila","pilao","pilaya"],
 "kha": ["khaya","khayi","khaye","khao","khaiye","khaiyega","khana","khaana","khane","khaane","khata","khaata","khati","khaati","khate","khaate","khaunga","khaungi","khayega","khayegi","khayenge","khaoge","khaogi","khake","khakar","kha_lo","khalo","kha_le","khale","khaliya","khalo_yaar","khila","khilao","khilana","khilaya","khilaye","kha_raha","kha_rha","kha_rahi","kha_rhi","kha_rahe","kha_rhe"],
 "so": ["soya","soyi","soye","soo","soona","sona","sone","soni","sota","sote","soti","sounga","soungi","soyega","soyegi","soyenge","soge","sogi","sojao","soja","sojaa","soke","sokar","so_jao","so_ja","so_gaya","sogaya","sogayi","sogaye"],
 "dekh": ["dekha","dekhi","dekhe","dekho","dekhiye","dekhiyega","dekhna","dekhne","dekhni","dekhta","dekhti","dekhte","dekhunga","dekhungi","dekhega","dekhegi","dekhenge","dekhoge","dekhogi","dekhke","dekhkar","dekh_lo","dekhlo","dekh_le","dekhle","dekhliya","dekh_raha","dekh_rha","dekh_rahi","dekh_rhi","dekh_rahe","dekh_rhe","dekhein","dekhen","dikha","dikhao","dikhana","dikhaya","dikhaye","dikh","dikhta","dikhti","dikhte","dikhega","dikhegi","dikhai","dikhayi"],
 "sun": ["suna","suni","sune","suno","suniye","suniyega","sunna","sunne","sunni","sunta","sunti","sunte","sununga","sunungi","sunega","sunegi","sunenge","sunoge","sunogi","sunke","sunkar","sun_lo","sunlo","sun_le","sunle","sunliya","sun_raha","sun_rha","sun_rahi","sun_rhi","sun_rahe","sun_rhe","sunein","sunen","sunai","sunayi","sunao","sunana","sunaya","sunaye"],
 "bol": ["bola","boli","bole","bolo","boliye","boliyega","bolna","bolne","bolni","bolta","bolti","bolte","bolunga","bolungi","bolega","bolegi","bolenge","bologe","bologi","bolke","bolkar","bol_do","boldo","bol_de","bolde","boldiya","bol_raha","bol_rha","bol_rahi","bol_rhi","bol_rahe","bol_rhe","bolein","bolen","bulao","bulana","bulaya","bulaye","bula","bulaoge"],
}

def fv(w):
    return w.replace("_", "")

def regular_paradigm(stem):
    """Generic -na verb paradigm for consonant-final stems."""
    s = stem
    forms = [s, s + "o", s + "iye", s + "iyega", s + "ein", s + "en", s + "na", s + "ne", s + "ni",
             s + "ta", s + "ti", s + "te", s + "ke", s + "kar", s + "a", s + "i", s + "e",
             s + "unga", s + "ungi", s + "ega", s + "egi", s + "enge", s + "oge", s + "ogi",
             s + "_lo", s + "_le", s + "_do", s + "_de", s + "_raha", s + "_rahi", s + "_rahe",
             s + "_rha", s + "_rhi", s + "_rhe", s + "wa", s + "wao", s + "wana", s + "ao", s + "ana", s + "aya", s + "aye"]
    return forms

def vowel_paradigm(stem):
    """Vowel-final stems take a y-glide before -ega/-egi/-enge and in the perfective."""
    s = stem
    forms = [s, s + "o", s + "iye", s + "iyega", s + "ein", s + "en", s + "na", s + "ne", s + "ni",
             s + "ta", s + "ti", s + "te", s + "ke", s + "kar", s + "unga", s + "ungi", s + "oge", s + "ogi",
             s + "ya", s + "yi", s + "ye", s + "yega", s + "yegi", s + "yenge",
             s + "_lo", s + "_do", s + "_raha", s + "_rahi", s + "_rahe", s + "_rha", s + "_rhi", s + "_rhe", s + "wa", s + "wao", s + "wana"]
    if s.endswith("a"):
        forms += [s + "o", s + "ao", s + "ana", s + "yenge", s[:-1] + "ao", s + "ye"]
    return forms


def phonetic_variants(w):
    """Systematic, conservative alternate spellings (all treated as valid words)."""
    out = set()
    if len(w) < 3:
        return out
    if w.endswith("a") and not w.endswith("aa"):
        out.add(w + "a")           # kya -> kyaa
    if w.endswith("aa"):
        out.add(w[:-1])            # kyaa -> kya
    if w.endswith("i") and not w.endswith(("ii", "ee")):
        out.add(w[:-1] + "ee")     # nahi -> nahee
        out.add(w + "i")           # nahi -> nahii
    if w.endswith("ee"):
        out.add(w[:-2] + "i")
    if "ph" in w:
        out.add(w.replace("ph", "f"))
    if w.startswith("f") and len(w) > 3:
        out.add("ph" + w[1:])
    if "sh" in w:
        out.add(w.replace("sh", "s")) if len(w) > 4 else None
    if "kh" in w and len(w) > 4:
        out.add(w.replace("kh", "k"))
    if "j" in w and len(w) > 4:
        out.add(w.replace("j", "z"))
    if "z" in w and len(w) > 4:
        out.add(w.replace("z", "j"))
    if "v" in w and len(w) > 3:
        out.add(w.replace("v", "w"))
    if "w" in w and len(w) > 3:
        out.add(w.replace("w", "v"))
    if "aa" in w and len(w) > 4:
        out.add(w.replace("aa", "a"))
    # vowel-dropping chat style (only for longer words): "bahut" -> "bhut"? keep minimal
    return {v for v in out if v != w and re.fullmatch(r"[a-z]+", v)}

def main():
    entries = {}  # canonical -> (freq, set(variants))
    def add(canon, freq, variants=()):
        if "_" in canon:
            return  # phrases are not word-level vocabulary
        canon = canon.lower()
        if not re.fullmatch(r"[a-z]+", canon) or re.search(r"(.)\1\1", canon):
            return
        f, vs = entries.get(canon, (0, set()))
        for v in variants:
            if "_" in v:
                continue
            v = v.lower()
            if v != canon and re.fullmatch(r"[a-z]+", v) and not re.search(r"(.)\1\1", v):
                vs.add(v)
        entries[canon] = (max(f, freq), vs)

    for tier, block in CORE.items():
        for tok in block.split():
            parts = tok.split("|")
            canon = parts[0]
            add(canon, T[tier], parts[1:])
            if tier <= 4:
                add(canon, T[tier], phonetic_variants(canon.lower()))

    for item in VERBS:
        stem, tier = item.split(":")
        tier = int(tier)
        if stem in IRREG:
            forms = IRREG[stem]
        elif stem[-1] in "aeiou":
            forms = vowel_paradigm(stem)
        else:
            forms = regular_paradigm(stem)
        add(stem, T[tier])
        # irregular tables are authoritative; regular paradigm is added too for safety
        for f in forms:
            add(f, T[min(6, tier + 1)])
        for f in forms[:12]:
            add(f, T[min(6, tier + 1)], phonetic_variants(f.lower()))

    for tier, words in AUX.items():
        for w in words.split():
            add(w, T[tier])
    lines = ["# GENERATED by scripts/gen_hinglish_lexicon.py - do not edit by hand."]
    for canon in sorted(entries):
        f, vs = entries[canon]
        lines.append(f"{canon}\t{f}\t{','.join(sorted(vs))}")
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    total = len(entries) + sum(len(v) for _, v in entries.values())
    print(f"wrote {OUT} : {len(entries)} headwords, ~{total} total spellings")

if __name__ == "__main__":
    main()
